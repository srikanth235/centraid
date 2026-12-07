import AuthenticationServices
import Foundation
import LocalAuthentication

enum LockerAutofill {
    enum MatchMode: String, Codable, Equatable, Sendable, CaseIterable {
        case domain
        case host
        case startsWith = "starts_with"
        case exact
        case regex
        case never

        init?(rawMode: String?) {
            guard let raw = rawMode?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty else {
                self = .domain
                return
            }
            self.init(rawValue: raw)
        }
    }

    struct Address: Equatable, Sendable {
        let value: String
        let matchMode: MatchMode

        init(value: String, matchMode: MatchMode = .domain) {
            self.value = value
            self.matchMode = matchMode
        }
    }

    struct Passkey: Equatable, Sendable {
        let id: String
        let itemID: String
        let rpID: String
        let rpName: String?
        let credentialID: Data
        let userHandle: Data
        let userName: String?
        let displayName: String?
        let signCount: Int64

        init(
            id: String,
            itemID: String,
            rpID: String,
            rpName: String? = nil,
            credentialID: Data,
            userHandle: Data,
            userName: String? = nil,
            displayName: String? = nil,
            signCount: Int64 = 0
        ) {
            self.id = id
            self.itemID = itemID
            self.rpID = rpID
            self.rpName = rpName
            self.credentialID = credentialID
            self.userHandle = userHandle
            self.userName = userName
            self.displayName = displayName
            self.signCount = signCount
        }
    }

    struct PasskeyDescriptor: Equatable, Sendable {
        let rpID: String
        let rpName: String?
        let userName: String?
        let displayName: String?
        let signCount: Int64
        let summary: String
    }

    struct Item: Equatable, Sendable {
        let id: String
        let title: String
        let username: String?
        let reprompt: Bool
        let urls: [Address]
        let passkeys: [Passkey]

        init(
            id: String,
            title: String,
            username: String? = nil,
            reprompt: Bool = false,
            urls: [Address] = [],
            passkeys: [Passkey] = []
        ) {
            self.id = id
            self.title = title
            self.username = username
            self.reprompt = reprompt
            self.urls = urls
            self.passkeys = passkeys
        }
    }

    enum RepromptOutcome: Equatable, Sendable {
        case notRequired
        case passed
        case cancelled
        case unavailable
        case lockedOut
        case failed
    }

    static func requiresReprompt(item: Item) -> Bool {
        item.reprompt
    }

    static func authorizeReprompt(
        item: Item,
        reason: String,
        evaluate: (@Sendable (String) async -> RepromptOutcome)? = nil
    ) async -> RepromptOutcome {
        guard requiresReprompt(item: item) else { return .notRequired }
        if let evaluate { return await evaluate(reason) }
        return await evaluateDeviceOwnerAuthentication(reason: reason)
    }

    static func evaluateDeviceOwnerAuthentication(reason: String) async -> RepromptOutcome {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            return outcome(for: error)
        }
        return await withCheckedContinuation { continuation in
            context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { passed, evalError in
                continuation.resume(returning: passed ? .passed : outcome(for: evalError))
            }
        }
    }

    static func outcome(for error: Error?) -> RepromptOutcome {
        guard let laError = error as? LAError else { return .failed }
        switch laError.code {
        case .userCancel, .systemCancel, .appCancel: return .cancelled
        case .biometryLockout: return .lockedOut
        case .passcodeNotSet, .biometryNotAvailable, .biometryNotEnrolled: return .unavailable
        default: return .failed
        }
    }

    static func passkeyDescriptor(for passkey: Passkey) -> PasskeyDescriptor {
        let rp = passkey.rpName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let effectiveRP = (rp?.isEmpty == false ? rp : nil) ?? passkey.rpID
        let user = passkey.userName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let display = passkey.displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let effectiveUser = (user?.isEmpty == false ? user : nil)
            ?? (display?.isEmpty == false ? display : nil)
        var parts = [effectiveRP]
        if let effectiveUser { parts.append(effectiveUser) }
        parts.append("sign_count=\(passkey.signCount)")
        return PasskeyDescriptor(
            rpID: passkey.rpID,
            rpName: passkey.rpName,
            userName: passkey.userName,
            displayName: passkey.displayName,
            signCount: passkey.signCount,
            summary: parts.joined(separator: " · ")
        )
    }

    static func passkeyIdentity(for passkey: Passkey) -> ASPasskeyCredentialIdentity {
        let user = passkey.userName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let display = passkey.displayName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let effectiveUser = (user?.isEmpty == false ? user : nil)
            ?? (display?.isEmpty == false ? display : nil)
            ?? passkey.rpName
            ?? passkey.rpID
        return ASPasskeyCredentialIdentity(
            relyingPartyIdentifier: passkey.rpID,
            userName: effectiveUser,
            credentialID: passkey.credentialID,
            userHandle: passkey.userHandle,
            recordIdentifier: "\(passkey.itemID):\(passkey.id)"
        )
    }

    static func passwordIdentity(
        for item: Item,
        serviceIdentifier: String,
        type: ASCredentialServiceIdentifier.IdentifierType = .URL
    ) -> ASPasswordCredentialIdentity? {
        let user = item.username?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !user.isEmpty, !serviceIdentifier.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        let service = ASCredentialServiceIdentifier(identifier: serviceIdentifier, type: type)
        return ASPasswordCredentialIdentity(serviceIdentifier: service, user: user, recordIdentifier: item.id)
    }

    static func matchingItems(_ items: [Item], for service: ASCredentialServiceIdentifier) -> [Item] {
        items.filter { item in
            item.urls.contains { matches(storedURL: $0.value, mode: $0.matchMode, against: service) }
        }
    }

    static func matchingItems(_ items: [Item], for serviceIdentifier: String) -> [Item] {
        items.filter { item in
            item.urls.contains { matches(storedURL: $0.value, mode: $0.matchMode, against: serviceIdentifier) }
        }
    }

    static func matchingPasskeys(
        _ passkeys: [Passkey],
        rpID: String,
        allowedCredentialIDs: [Data] = []
    ) -> [Passkey] {
        let targetRP = rpID.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        guard !targetRP.isEmpty else { return [] }
        let allowed = Set(allowedCredentialIDs)
        return passkeys.filter { passkey in
            guard passkey.rpID.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == targetRP else {
                return false
            }
            return allowed.isEmpty || allowed.contains(passkey.credentialID)
        }
    }

    static func matches(storedURL: String, mode: MatchMode, against service: ASCredentialServiceIdentifier) -> Bool {
        matches(storedURL: storedURL, mode: mode, against: service.identifier)
    }

    static func matches(storedURL: String, mode: MatchMode, against serviceIdentifier: String) -> Bool {
        let stored = storedURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let asked = serviceIdentifier.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !stored.isEmpty, !asked.isEmpty else { return false }

        switch mode {
        case .never:
            return false
        case .domain:
            return domainMatches(stored: stored, ident: asked)
        case .host:
            return hostMatches(stored: stored, ident: asked)
        case .exact:
            return exactMatches(stored: stored, ident: asked)
        case .startsWith:
            return normalizeSchemeHost(asked).hasPrefix(normalizeSchemeHost(stored))
        case .regex:
            guard let regex = try? NSRegularExpression(pattern: stored) else { return false }
            let range = NSRange(asked.startIndex..<asked.endIndex, in: asked)
            return regex.firstMatch(in: asked, range: range) != nil
        }
    }

    private enum ParsedURI: Equatable {
        case androidApp(pkg: String)
        case web(scheme: String?, host: String, port: UInt16?, normPort: UInt16?, rest: String)
    }

    private static func parseURI(_ raw: String) -> ParsedURI? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        if trimmed.lowercased().hasPrefix("androidapp://") {
            let tail = String(trimmed.dropFirst("androidapp://".count))
            let pkg = tail.split(whereSeparator: { ["/", "?", "#"].contains($0) }).first.map(String.init)?
                .trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
            return pkg.isEmpty ? nil : .androidApp(pkg: pkg)
        }
        let scheme: String?
        let afterScheme: String
        if let range = trimmed.range(of: "://") {
            let candidate = String(trimmed[..<range.lowerBound])
            if candidate.isEmpty || candidate.contains(where: { ["/", "?", "#", ":"].contains($0) }) {
                return nil
            }
            scheme = candidate.lowercased()
            afterScheme = String(trimmed[range.upperBound...])
        } else {
            scheme = nil
            afterScheme = trimmed
        }
        let authorityRaw: String
        let rest: String
        if let split = afterScheme.firstIndex(where: { ["/", "?", "#"].contains($0) }) {
            authorityRaw = String(afterScheme[..<split])
            rest = String(afterScheme[split...])
        } else {
            authorityRaw = afterScheme
            rest = ""
        }
        let authority = authorityRaw.split(separator: "@").last.map(String.init) ?? authorityRaw
        guard !authority.isEmpty else { return nil }

        let host: String
        let port: UInt16?
        if authority.hasPrefix("[") {
            guard let close = authority.firstIndex(of: "]") else { return nil }
            host = String(authority[...close]).lowercased()
            let tail = String(authority[authority.index(after: close)...])
            if tail.isEmpty {
                port = nil
            } else if tail.hasPrefix(":") {
                let portText = String(tail.dropFirst())
                if portText.isEmpty {
                    port = nil
                } else if let parsed = UInt16(portText) {
                    port = parsed
                } else {
                    return nil
                }
            } else {
                return nil
            }
        } else if let colon = authority.firstIndex(of: ":") {
            host = String(authority[..<colon]).trimmingCharacters(in: CharacterSet(charactersIn: ".")).lowercased()
            let portText = String(authority[authority.index(after: colon)...])
            if portText.isEmpty {
                port = nil
            } else if let parsed = UInt16(portText) {
                port = parsed
            } else {
                return nil
            }
        } else {
            host = authority.trimmingCharacters(in: CharacterSet(charactersIn: ".")).lowercased()
            port = nil
        }
        guard !host.isEmpty else { return nil }
        let normPort: UInt16?
        switch (scheme, port) {
        case ("http", 80), ("https", 443): normPort = nil
        default: normPort = port
        }
        return .web(scheme: scheme, host: host, port: port, normPort: normPort, rest: rest)
    }

    private static func androidPackage(_ uri: ParsedURI) -> String? {
        switch uri {
        case .androidApp(let pkg): return pkg
        case .web(scheme: nil, host: let host, port: nil, normPort: _, rest: let rest) where rest.isEmpty:
            return host
        case .web:
            return nil
        }
    }

    private static let twoLabelPublicSuffixes: Set<String> = [
        "co.uk", "org.uk", "ac.uk", "gov.uk", "me.uk", "net.uk",
        "com.au", "net.au", "org.au", "edu.au", "gov.au",
        "co.jp", "ne.jp", "or.jp", "ac.jp", "go.jp",
        "co.nz", "org.nz", "govt.nz",
        "com.br", "org.br", "net.br",
        "co.in", "org.in", "net.in", "gov.in",
        "co.za", "org.za",
        "co.kr", "or.kr",
        "com.cn", "org.cn", "net.cn",
        "com.tw", "org.tw",
        "com.hk", "org.hk",
        "com.sg", "org.sg",
        "com.mx", "org.mx",
        "com.tr", "org.tr",
    ]

    private static func isIPHost(_ host: String) -> Bool {
        host.hasPrefix("[") || host.allSatisfy { $0.isASCII && ($0.isNumber || $0 == ".") }
    }

    private static func baseDomain(_ host: String) -> String {
        guard !isIPHost(host) else { return host }
        let parts = host.split(separator: ".", omittingEmptySubsequences: false).map(String.init)
        guard parts.count >= 3 else { return host }
        let two = parts.suffix(2).joined(separator: ".")
        if twoLabelPublicSuffixes.contains(two) {
            return parts.count >= 4 ? parts.suffix(3).joined(separator: ".") : host
        }
        return two
    }

    private static func normalizeSchemeHost(_ raw: String) -> String {
        switch parseURI(raw) {
        case .androidApp(let pkg):
            return "androidapp://\(pkg)"
        case let .web(scheme, host, port, _, rest):
            var out = ""
            if let scheme { out += "\(scheme)://" }
            out += host
            if let port { out += ":\(port)" }
            out += rest
            return out
        case nil:
            return raw.trimmingCharacters(in: .whitespacesAndNewlines)
        }
    }

    private static func exactMatches(stored: String, ident: String) -> Bool {
        switch (parseURI(stored), parseURI(ident)) {
        case let (.androidApp(a), .androidApp(b)):
            return a == b
        case let (.web(sa, ha, pa, _, ra), .web(sb, hb, pb, _, rb)):
            return sa == sb && ha == hb && pa == pb && ra == rb
        default:
            return stored == ident
        }
    }

    private static func hostMatches(stored: String, ident: String) -> Bool {
        switch (parseURI(stored), parseURI(ident)) {
        case (.androidApp(let pkg), let other), (let other, .androidApp(let pkg)):
            return other.flatMap(androidPackage) == pkg
        case let (.web(_, ha, _, pa, _), .web(_, hb, _, pb, _)):
            return ha == hb && pa == pb
        default:
            return false
        }
    }

    private static func domainMatches(stored: String, ident: String) -> Bool {
        switch (parseURI(stored), parseURI(ident)) {
        case (.androidApp(let pkg), let other), (let other, .androidApp(let pkg)):
            return other.flatMap(androidPackage) == pkg
        case let (.web(_, ha, _, _, _), .web(_, hb, _, _, _)):
            return baseDomain(ha) == baseDomain(hb)
        default:
            return false
        }
    }
}

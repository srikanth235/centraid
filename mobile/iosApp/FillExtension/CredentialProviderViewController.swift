import AuthenticationServices
import SwiftUI

/// What iOS calls when the member picks Centraid to fill, to save or to sign in with a passkey. Every request
/// opens a page: nothing is given without the owner check, so the silent road always asks for one.
final class CredentialProviderViewController: ASCredentialProviderViewController {
    private lazy var pages = FillPages { [weak self] answer in self?.finish(answer) }
    private var passkey: (site: String, clientDataHash: Data)?
    private var forCode = false
    private var ended = false

    override func viewDidLoad() {
        super.viewDidLoad()
        let host = UIHostingController(rootView: FillPageView(pages: pages))
        addChild(host)
        host.view.frame = view.bounds
        host.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.addSubview(host.view)
        host.didMove(toParent: self)
        watchTheHost()
    }

    // MARK: Filling

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        fill(serviceIdentifiers, boxes: [.username, .password])
    }

    @available(iOS 18.0, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        forCode = true
        fill(serviceIdentifiers, boxes: [.code])
    }

    private func fill(_ identifiers: [ASCredentialServiceIdentifier], boxes: [Centraid_Core_V1_LockerFillBox]) {
        var ask = Centraid_Core_V1_LockerFillAsk()
        ask.place = Self.place(identifiers.first)
        ask.boxes = boxes
        pages.start(.fill(ask))
    }

    /// The first identifier is the most exact one. A URL carries its scheme and a domain is the bare name.
    private static func place(_ identifier: ASCredentialServiceIdentifier?) -> Centraid_Core_V1_LockerFillPlace {
        .with { $0.address = identifier?.identifier ?? "" }
    }

    // MARK: Without a page

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        cancel(.userInteractionRequired)
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
        if let request = credentialRequest as? ASPasskeyCredentialRequest,
           let identity = request.credentialIdentity as? ASPasskeyCredentialIdentity {
            signIn(
                site: identity.relyingPartyIdentifier, clientDataHash: request.clientDataHash,
                allow: [identity.credentialID], passwordToo: false
            )
        } else {
            prepareCredentialList(for: [credentialRequest.credentialIdentity.serviceIdentifier])
        }
    }

    // MARK: Passkeys

    override func prepareCredentialList(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        requestParameters: ASPasskeyCredentialRequestParameters
    ) {
        signIn(
            site: requestParameters.relyingPartyIdentifier, clientDataHash: requestParameters.clientDataHash,
            allow: requestParameters.allowedCredentials, passwordToo: !serviceIdentifiers.isEmpty
        )
    }

    private func signIn(site: String, clientDataHash: Data, allow: [Data], passwordToo: Bool) {
        passkey = (site, clientDataHash)
        var ask = Centraid_Core_V1_LockerPasskeyUseAsk()
        ask.client = Self.client(clientDataHash)
        ask.site = site
        ask.allow = allow
        ask.passwordToo = passwordToo
        pages.start(.passkeyUse(ask))
    }

    override func prepareInterface(forPasskeyRegistration registrationRequest: any ASCredentialRequest) {
        guard let request = registrationRequest as? ASPasskeyCredentialRequest,
              let identity = request.credentialIdentity as? ASPasskeyCredentialIdentity else {
            cancel(.failed)
            return
        }
        passkey = (identity.relyingPartyIdentifier, request.clientDataHash)
        var ask = Centraid_Core_V1_LockerPasskeyNewAsk()
        ask.client = Self.client(request.clientDataHash)
        ask.site = identity.relyingPartyIdentifier
        ask.userHandle = identity.userHandle
        ask.userName = identity.userName
        ask.algorithms = request.supportedAlgorithms.map { Int32($0.rawValue) }
        if #available(iOS 18.0, *) {
            ask.exclude = request.excludedCredentials?.map(\.credentialID) ?? []
        }
        pages.start(.passkeyNew(ask))
    }

    /// iOS gives a passkey request only to the page or app its site belongs to.
    private static func client(_ hash: Data) -> Centraid_Core_V1_LockerPasskeyClient {
        .with {
            $0.clientDataHash = hash
            $0.siteChecked = true
        }
    }

    // MARK: Saving

    @available(iOS 26.2, *)
    override func performWithoutUserInteractionIfPossible(savePasswordRequest: ASSavePasswordRequest) {
        cancel(.userInteractionRequired)
    }

    @available(iOS 26.2, *)
    override func prepareInterface(for savePasswordRequest: ASSavePasswordRequest) {
        var ask = Centraid_Core_V1_LockerSaveAsk()
        ask.place = Self.place(savePasswordRequest.serviceIdentifier)
        ask.username = savePasswordRequest.credential.user
        ask.password = savePasswordRequest.credential.password
        pages.start(.save(ask))
    }

    // MARK: The answer

    private func finish(_ answer: Centraid_Core_V1_ShellFillAnswer.OneOf_Answer) {
        guard !ended else { return }
        switch answer {
        case .login(let login):
            ended = true
            if #available(iOS 18.0, *), forCode {
                extensionContext.completeOneTimeCodeRequest(using: ASOneTimeCodeCredential(code: login.code))
            } else {
                let credential = ASPasswordCredential(user: login.username, password: login.password)
                extensionContext.completeRequest(withSelectedCredential: credential)
            }
        case .passkeyMade(let made):
            guard let passkey else { return cancel(.failed) }
            ended = true
            extensionContext.completeRegistrationRequest(using: ASPasskeyRegistrationCredential(
                relyingParty: passkey.site, clientDataHash: passkey.clientDataHash,
                credentialID: made.credentialID, attestationObject: made.attestationObject
            ))
        case .passkeySigned(let signed):
            guard let passkey else { return cancel(.failed) }
            ended = true
            extensionContext.completeAssertionRequest(using: ASPasskeyAssertionCredential(
                userHandle: signed.userHandle, relyingParty: passkey.site, signature: signed.signature,
                clientDataHash: passkey.clientDataHash, authenticatorData: signed.authenticatorData,
                credentialID: signed.credentialID
            ))
        case .saved:
            ended = true
            if #available(iOS 26.2, *) { extensionContext.completeSavePasswordRequest() }
        case .ended(let end):
            if #available(iOS 18.0, *), end.alreadyHere {
                cancel(.matchedExcludedCredential)
            } else {
                cancel(.userCanceled)
            }
        }
    }

    private func cancel(_ code: ASExtensionError.Code) {
        guard !ended else { return }
        ended = true
        extensionContext.cancelRequest(withError: ASExtensionError(code))
    }

    // MARK: The app in front

    private func watchTheHost() {
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(hostSteppedBack), name: .NSExtensionHostWillResignActive, object: nil)
        center.addObserver(self, selector: #selector(hostCameBack), name: .NSExtensionHostDidBecomeActive, object: nil)
        center.addObserver(self, selector: #selector(hostLeft), name: .NSExtensionHostDidEnterBackground, object: nil)
    }

    @objc private func hostSteppedBack() { pages.covered = !pages.asksOwner }

    @objc private func hostCameBack() { pages.covered = false }

    @objc private func hostLeft() {
        pages.covered = true
        pages.leave()
        cancel(.userCanceled)
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        pages.appeared()
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        pages.leave()
        cancel(.userCanceled)
    }
}

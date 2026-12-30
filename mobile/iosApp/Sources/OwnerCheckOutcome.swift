import LocalAuthentication

/// What the core is told of an owner check, from the app and from the fill extension alike.
enum OwnerCheckOutcome {
    static func of(
        available: Bool, errorCode: Int?, passed: Bool
    ) -> Centraid_Core_V1_ShellEffectResult.OneOf_Outcome {
        var owner = Centraid_Core_V1_ShellOwner()
        if !available {
            if errorCode == LAError.passcodeNotSet.rawValue {
                owner.noPasscode = true
                return .owner(owner)
            }
            var failed = Centraid_Core_V1_ShellFailed()
            failed.grant = .unavailable
            failed.reason = EffectReason.unavailable
            return .failed(failed)
        }
        if passed {
            owner.passed = true
            return .owner(owner)
        }
        if let errorCode, [LAError.userCancel.rawValue, LAError.systemCancel.rawValue, LAError.appCancel.rawValue].contains(errorCode) {
            owner.cancelled = true
            return .owner(owner)
        }
        if errorCode == LAError.passcodeNotSet.rawValue {
            owner.noPasscode = true
            return .owner(owner)
        }
        if errorCode == LAError.authenticationFailed.rawValue {
            return .owner(owner) // The OS denied the owner's check.
        }
        var failed = Centraid_Core_V1_ShellFailed()
        failed.grant = .unavailable
        failed.reason = EffectReason.unavailable
        return .failed(failed)
    }

    static var biometry: String {
        let context = LAContext()
        var error: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error) else {
            return "passcode"
        }
        switch context.biometryType {
        case .faceID: return "face"
        case .touchID: return "fingerprint"
        case .opticID: return "optic"
        default: return "passcode"
        }
    }
}

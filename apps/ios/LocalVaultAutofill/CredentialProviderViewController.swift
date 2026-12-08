import AuthenticationServices
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController {
    private var entries: [AutofillEntry] = []

    override func viewDidLoad() {
        super.viewDidLoad()
        entries = AutofillIndex.load()
        view.backgroundColor = .systemBackground
        let label = UILabel()
        label.text = entries.isEmpty ? "Ouvrez LocalVault pour préparer le remplissage." : "\(entries.count) entrée(s) prête(s)."
        label.numberOfLines = 0
        label.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(label)
        NSLayoutConstraint.activate([
            label.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 20),
            label.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -20),
            label.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        entries = filtered(serviceIdentifiers)
    }

    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        entries = filtered(serviceIdentifiers).filter { $0.totpSecret != nil }
    }

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        let identity = credentialRequest.credentialIdentity
        guard let entry = match(identity) else {
            cancel(.userInteractionRequired)
            return
        }
        switch credentialRequest.type {
        case .password:
            extensionContext.completeRequest(
                withSelectedCredential: ASPasswordCredential(user: entry.username, password: entry.password),
                completionHandler: nil
            )
        case .oneTimeCode:
            guard let uri = entry.totpSecret, let code = TotpCode.current(uri: uri) else {
                cancel(.credentialIdentityNotFound)
                return
            }
            extensionContext.completeOneTimeCodeRequest(using: ASOneTimeCodeCredential(code: code), completionHandler: nil)
        default:
            cancel(.credentialIdentityNotFound)
        }
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
        provideCredentialWithoutUserInteraction(for: credentialRequest)
    }

    private func filtered(_ serviceIdentifiers: [ASCredentialServiceIdentifier]) -> [AutofillEntry] {
        let loaded = AutofillIndex.load()
        guard !serviceIdentifiers.isEmpty else { return loaded }
        return loaded.filter { entry in
            serviceIdentifiers.contains { identifier in
                identifier.identifier.contains(entry.domain) || entry.domain.contains(identifier.identifier)
            }
        }
    }

    private func match(_ identity: any ASCredentialIdentity) -> AutofillEntry? {
        if let record = identity.recordIdentifier, let found = entries.first(where: { $0.id == record }) {
            return found
        }
        let domain = identity.serviceIdentifier.identifier
        return entries.first { entry in
            (domain.contains(entry.domain) || entry.domain.contains(domain)) && (identity.user.isEmpty || entry.username == identity.user)
        }
    }

    private func cancel(_ code: ASExtensionError.Code) {
        extensionContext.cancelRequest(withError: NSError(domain: ASExtensionErrorDomain, code: code.rawValue))
    }
}

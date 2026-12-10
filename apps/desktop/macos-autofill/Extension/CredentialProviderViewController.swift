import AppKit
import AuthenticationServices
import LocalAuthentication

@objc(CredentialProviderViewController)
final class CredentialProviderViewController: ASCredentialProviderViewController,
    NSTableViewDataSource, NSTableViewDelegate, NSSearchFieldDelegate
{
    private var allEntries: [MacAutofillEntry] = []
    private var filteredEntries: [MacAutofillEntry] = []
    private var allPasskeys: [MacAutofillPasskey] = []
    private var filteredPasskeys: [MacAutofillPasskey] = []
    private var activePasskeyParams: Any?
    private var isOneTimeCodeOnly = false
    private var isPasskeyPicker = false
    private var isAuthenticated = false

    private let titleLabel = NSTextField(labelWithString: "LocalVault")
    private let searchField = NSSearchField()
    private let tableView = NSTableView()
    private let scrollView = NSScrollView()
    private let emptyLabel = NSTextField(wrappingLabelWithString: "Ouvrez LocalVault une fois pour synchroniser le remplissage automatique.")
    private let cancelButton = NSButton(title: "Annuler", target: nil, action: nil)

    override func loadView() {
        let root = NSView(frame: NSRect(x: 0, y: 0, width: 420, height: 360))
        view = root
        setupUI()
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        allEntries = MacAutofillStore.loadEntries()
        filteredEntries = allEntries
        tableView.reloadData()
        updateEmptyState()
    }

    private func setupUI() {
        titleLabel.font = NSFont.systemFont(ofSize: 15, weight: .semibold)
        titleLabel.translatesAutoresizingMaskIntoConstraints = false

        cancelButton.target = self
        cancelButton.action = #selector(cancelTapped)
        cancelButton.bezelStyle = .rounded
        cancelButton.translatesAutoresizingMaskIntoConstraints = false

        searchField.placeholderString = "Rechercher dans LocalVault"
        searchField.delegate = self
        searchField.translatesAutoresizingMaskIntoConstraints = false

        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("main"))
        column.resizingMask = .autoresizingMask
        tableView.addTableColumn(column)
        tableView.headerView = nil
        tableView.rowHeight = 46
        tableView.dataSource = self
        tableView.delegate = self
        tableView.doubleAction = #selector(rowActivated)
        tableView.target = self
        tableView.style = .inset

        scrollView.documentView = tableView
        scrollView.hasVerticalScroller = true
        scrollView.borderType = .bezelBorder
        scrollView.translatesAutoresizingMaskIntoConstraints = false

        emptyLabel.alignment = .center
        emptyLabel.textColor = .secondaryLabelColor
        emptyLabel.font = NSFont.systemFont(ofSize: 13)
        emptyLabel.translatesAutoresizingMaskIntoConstraints = false

        view.addSubview(titleLabel)
        view.addSubview(cancelButton)
        view.addSubview(searchField)
        view.addSubview(scrollView)
        view.addSubview(emptyLabel)

        NSLayoutConstraint.activate([
            titleLabel.topAnchor.constraint(equalTo: view.topAnchor, constant: 14),
            titleLabel.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),

            cancelButton.centerYAnchor.constraint(equalTo: titleLabel.centerYAnchor),
            cancelButton.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),

            searchField.topAnchor.constraint(equalTo: titleLabel.bottomAnchor, constant: 10),
            searchField.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
            searchField.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),

            scrollView.topAnchor.constraint(equalTo: searchField.bottomAnchor, constant: 10),
            scrollView.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 16),
            scrollView.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -16),
            scrollView.bottomAnchor.constraint(equalTo: view.bottomAnchor, constant: -14),

            emptyLabel.centerYAnchor.constraint(equalTo: scrollView.centerYAnchor),
            emptyLabel.leadingAnchor.constraint(equalTo: scrollView.leadingAnchor, constant: 20),
            emptyLabel.trailingAnchor.constraint(equalTo: scrollView.trailingAnchor, constant: -20),
        ])
    }

    @objc private func cancelTapped() {
        cancelRequest(.userCanceled)
    }

    @objc private func rowActivated() {
        let row = tableView.selectedRow
        guard row >= 0 else { return }
        if isPasskeyPicker {
            guard row < filteredPasskeys.count else { return }
            let pk = filteredPasskeys[row]
            if #available(macOS 14.0, *),
               let params = activePasskeyParams as? ASPasskeyCredentialRequestParameters
            {
                authenticateWithBiometrics(reason: "Déverrouillez LocalVault pour utiliser votre clé d'accès \(pk.rpId)") { [weak self] in
                    self?.deliverPasskeyAssertion(passkey: pk, clientDataHash: params.clientDataHash)
                }
            } else {
                cancelRequest(.failed)
            }
            return
        }
        guard row < filteredEntries.count else { return }
        let entry = filteredEntries[row]
        authenticateWithBiometrics(reason: "Déverrouillez LocalVault pour remplir \(entry.title)") { [weak self] in
            self?.deliverEntry(entry)
        }
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        isOneTimeCodeOnly = false
        isPasskeyPicker = false
        activePasskeyParams = nil
        allEntries = MacAutofillStore.loadEntries()
        let suggested = filterEntries(allEntries, serviceIdentifiers: serviceIdentifiers)
        if !suggested.isEmpty {
            let suggestedIds = Set(suggested.map { $0.id })
            allEntries = suggested + allEntries.filter { !suggestedIds.contains($0.id) }
        }
        applySearchFilter()
    }

    @available(macOS 14.0, *)
    override func prepareCredentialList(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        requestParameters: ASPasskeyCredentialRequestParameters
    ) {
        isOneTimeCodeOnly = false
        isPasskeyPicker = true
        activePasskeyParams = requestParameters
        let rp = requestParameters.relyingPartyIdentifier.lowercased()
        let allowed = Set(requestParameters.allowedCredentials.map { MacPasskeyCrypto.encodeBase64Url($0) })
        allPasskeys = MacAutofillStore.loadPasskeys().filter { pk in
            guard pk.rpId.lowercased() == rp else { return false }
            if !allowed.isEmpty && !allowed.contains(pk.credentialId) {
                return false
            }
            return true
        }
        filteredPasskeys = allPasskeys
        applySearchFilter()
    }

    @available(macOS 15.0, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        isOneTimeCodeOnly = true
        isPasskeyPicker = false
        activePasskeyParams = nil
        allEntries = MacAutofillStore.loadEntries().filter { $0.totpSecret != nil }
        applySearchFilter()
    }

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        cancelRequest(.userInteractionRequired)
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
        if #available(macOS 14.0, *), let pkRequest = credentialRequest as? ASPasskeyCredentialRequest {
            let passkeys = MacAutofillStore.loadPasskeys()
            guard let matched = matchPasskey(identity: pkRequest.credentialIdentity, in: passkeys) else {
                cancelRequest(.credentialIdentityNotFound)
                return
            }
            authenticateWithBiometrics(reason: "Déverrouillez LocalVault pour utiliser votre clé d'accès \(matched.rpId)") { [weak self] in
                self?.deliverPasskeyAssertion(passkey: matched, clientDataHash: pkRequest.clientDataHash)
            }
            return
        }

        allEntries = MacAutofillStore.loadEntries()
        guard let entry = matchEntry(identity: credentialRequest.credentialIdentity) else {
            cancelRequest(.credentialIdentityNotFound)
            return
        }
        if #available(macOS 15.0, *), credentialRequest.type == .oneTimeCode {
            isOneTimeCodeOnly = true
        } else {
            isOneTimeCodeOnly = false
        }
        authenticateWithBiometrics(reason: "Déverrouillez LocalVault pour remplir \(entry.title)") { [weak self] in
            self?.deliverEntry(entry)
        }
    }

    @available(macOS 14.0, *)
    override func prepareInterface(forPasskeyRegistration registrationRequest: any ASCredentialRequest) {
        guard let pkRequest = registrationRequest as? ASPasskeyCredentialRequest,
              let identity = pkRequest.credentialIdentity as? ASPasskeyCredentialIdentity
        else {
            cancelRequest(.failed)
            return
        }
        let rpId = identity.relyingPartyIdentifier
        let userName = identity.userName
        let userHandle = identity.userHandle

        authenticateWithBiometrics(reason: "Enregistrer une clé d'accès pour \(rpId) dans LocalVault") { [weak self] in
            guard let self else { return }
            guard let created = MacPasskeyCrypto.createPasskey(
                rpId: rpId,
                rpName: rpId,
                userName: userName,
                userDisplayName: userName,
                userHandle: userHandle
            ) else {
                self.cancelRequest(.failed)
                return
            }
            MacAutofillStore.appendPendingPasskey(created.passkey) {
                DispatchQueue.main.async {
                    let credential = ASPasskeyRegistrationCredential(
                        relyingParty: rpId,
                        clientDataHash: pkRequest.clientDataHash,
                        credentialID: created.credentialID,
                        attestationObject: created.attestationObject
                    )
                    self.extensionContext.completeRegistrationRequest(using: credential, completionHandler: nil)
                }
            }
        }
    }

    private func authenticateWithBiometrics(reason: String, onSuccess: @escaping () -> Void) {
        if isAuthenticated {
            onSuccess()
            return
        }
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            cancelRequest(.failed)
            return
        }
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { [weak self] success, _ in
            DispatchQueue.main.async {
                guard let self else { return }
                if success {
                    self.isAuthenticated = true
                    onSuccess()
                } else {
                    self.cancelRequest(.userCanceled)
                }
            }
        }
    }

    private func deliverEntry(_ entry: MacAutofillEntry) {
        if isOneTimeCodeOnly {
            if #available(macOS 15.0, *),
               let uri = entry.totpSecret,
               let code = MacTotpCode.current(uri: uri)
            {
                extensionContext.completeOneTimeCodeRequest(
                    using: ASOneTimeCodeCredential(code: code),
                    completionHandler: nil
                )
            } else {
                cancelRequest(.credentialIdentityNotFound)
            }
            return
        }
        extensionContext.completeRequest(
            withSelectedCredential: ASPasswordCredential(user: entry.username, password: entry.password),
            completionHandler: nil
        )
    }

    @available(macOS 14.0, *)
    private func deliverPasskeyAssertion(passkey: MacAutofillPasskey, clientDataHash: Data) {
        guard let signed = MacPasskeyCrypto.signAssertion(passkey: passkey, clientDataHash: clientDataHash) else {
            cancelRequest(.failed)
            return
        }
        let credential = ASPasskeyAssertionCredential(
            userHandle: signed.userHandle,
            relyingParty: passkey.rpId,
            signature: signed.signature,
            clientDataHash: clientDataHash,
            authenticatorData: signed.authenticatorData,
            credentialID: signed.credentialID
        )
        extensionContext.completeAssertionRequest(using: credential, completionHandler: nil)
    }

    private func matchEntry(identity: any ASCredentialIdentity) -> MacAutofillEntry? {
        if let rec = identity.recordIdentifier,
           let found = allEntries.first(where: { $0.id == rec })
        {
            return found
        }
        return allEntries.first { entry in
            domainMatches(serviceIdentifier: identity.serviceIdentifier, entryDomain: entry.domain)
                && (identity.user.isEmpty || entry.username == identity.user)
        }
    }

    @available(macOS 14.0, *)
    private func matchPasskey(identity: any ASCredentialIdentity, in list: [MacAutofillPasskey]) -> MacAutofillPasskey? {
        if let rec = identity.recordIdentifier,
           let found = list.first(where: { $0.credentialId == rec })
        {
            return found
        }
        if let pkIdent = identity as? ASPasskeyCredentialIdentity {
            let targetId = MacPasskeyCrypto.encodeBase64Url(pkIdent.credentialID)
            if let found = list.first(where: { $0.credentialId == targetId }) {
                return found
            }
            return list.first {
                $0.rpId.lowercased() == pkIdent.relyingPartyIdentifier.lowercased()
                    && $0.userName.lowercased() == pkIdent.userName.lowercased()
            }
        }
        return nil
    }

    private func filterEntries(
        _ entries: [MacAutofillEntry],
        serviceIdentifiers: [ASCredentialServiceIdentifier]
    ) -> [MacAutofillEntry] {
        guard !serviceIdentifiers.isEmpty else { return [] }
        return entries.filter { entry in
            serviceIdentifiers.contains { ident in
                domainMatches(serviceIdentifier: ident, entryDomain: entry.domain)
            }
        }
    }

    private func domainMatches(serviceIdentifier: ASCredentialServiceIdentifier, entryDomain: String) -> Bool {
        let target = normalizeDomain(entryDomain)
        let host = normalizeServiceHost(serviceIdentifier)
        guard !target.isEmpty, !host.isEmpty, target.contains("."), host.contains(".") else {
            return false
        }
        return host == target || host.hasSuffix("." + target)
    }

    private func normalizeServiceHost(_ identifier: ASCredentialServiceIdentifier) -> String {
        let raw = identifier.identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        if let url = URL(string: raw), let host = url.host {
            return normalizeDomain(host)
        }
        return normalizeDomain(raw)
    }

    private func normalizeDomain(_ raw: String) -> String {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let slash = cleaned.firstIndex(of: "/") { cleaned = String(cleaned[..<slash]) }
        if let colon = cleaned.firstIndex(of: ":") { cleaned = String(cleaned[..<colon]) }
        if cleaned.hasPrefix("www.") { cleaned = String(cleaned.dropFirst(4)) }
        return cleaned
    }

    private func applySearchFilter() {
        let q = searchField.stringValue.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if isPasskeyPicker {
            filteredPasskeys = q.isEmpty ? allPasskeys : allPasskeys.filter {
                $0.title.lowercased().contains(q)
                    || $0.userName.lowercased().contains(q)
                    || $0.rpId.lowercased().contains(q)
            }
        } else {
            filteredEntries = q.isEmpty ? allEntries : allEntries.filter {
                $0.title.lowercased().contains(q)
                    || $0.username.lowercased().contains(q)
                    || $0.domain.lowercased().contains(q)
            }
        }
        tableView.reloadData()
        updateEmptyState()
    }

    private func updateEmptyState() {
        if isPasskeyPicker {
            emptyLabel.stringValue = "Aucune clé d'accès LocalVault pour ce site."
            emptyLabel.isHidden = !filteredPasskeys.isEmpty
        } else {
            emptyLabel.stringValue = "Ouvrez LocalVault une fois pour synchroniser le remplissage automatique."
            emptyLabel.isHidden = !filteredEntries.isEmpty
        }
    }

    private func cancelRequest(_ code: ASExtensionError.Code) {
        extensionContext.cancelRequest(
            withError: NSError(domain: ASExtensionErrorDomain, code: code.rawValue)
        )
    }

    // MARK: - NSSearchFieldDelegate

    func controlTextDidChange(_ obj: Notification) {
        applySearchFilter()
    }

    // MARK: - NSTableViewDataSource / Delegate

    func numberOfRows(in tableView: NSTableView) -> Int {
        isPasskeyPicker ? filteredPasskeys.count : filteredEntries.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        let cellId = NSUserInterfaceItemIdentifier("lvCell")
        let cell = (tableView.makeView(withIdentifier: cellId, owner: self) as? NSTableCellView) ?? {
            let v = NSTableCellView()
            v.identifier = cellId
            let title = NSTextField(labelWithString: "")
            title.font = NSFont.systemFont(ofSize: 13, weight: .semibold)
            title.lineBreakMode = .byTruncatingTail
            title.translatesAutoresizingMaskIntoConstraints = false
            title.tag = 1
            let sub = NSTextField(labelWithString: "")
            sub.font = NSFont.systemFont(ofSize: 11.5)
            sub.textColor = .secondaryLabelColor
            sub.lineBreakMode = .byTruncatingTail
            sub.translatesAutoresizingMaskIntoConstraints = false
            sub.tag = 2
            v.addSubview(title)
            v.addSubview(sub)
            NSLayoutConstraint.activate([
                title.topAnchor.constraint(equalTo: v.topAnchor, constant: 5),
                title.leadingAnchor.constraint(equalTo: v.leadingAnchor, constant: 8),
                title.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -8),
                sub.topAnchor.constraint(equalTo: title.bottomAnchor, constant: 2),
                sub.leadingAnchor.constraint(equalTo: v.leadingAnchor, constant: 8),
                sub.trailingAnchor.constraint(equalTo: v.trailingAnchor, constant: -8),
            ])
            return v
        }()

        let titleField = cell.viewWithTag(1) as? NSTextField
        let subField = cell.viewWithTag(2) as? NSTextField

        if isPasskeyPicker {
            let pk = filteredPasskeys[row]
            titleField?.stringValue = pk.userName.isEmpty ? pk.title : pk.userName
            subField?.stringValue = "Clé d'accès · \(pk.rpId)"
        } else {
            let entry = filteredEntries[row]
            titleField?.stringValue = entry.title
            subField?.stringValue = entry.username.isEmpty ? entry.domain : "\(entry.username) · \(entry.domain)"
        }
        return cell
    }

    func tableViewSelectionDidChange(_ notification: Notification) {
        if tableView.selectedRow >= 0 {
            rowActivated()
        }
    }
}

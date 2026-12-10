import AuthenticationServices
import LocalAuthentication
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController,
    UITableViewDataSource, UITableViewDelegate, UISearchBarDelegate
{
    private var allEntries: [AutofillEntry] = []
    private var suggestedEntries: [AutofillEntry] = []
    private var filteredEntries: [AutofillEntry] = []
    private var allPasskeys: [AutofillPasskey] = []
    private var filteredPasskeys: [AutofillPasskey] = []
    private var activePasskeyParams: Any?
    private var pendingCredentialRequest: (any ASCredentialRequest)?
    private var pendingPasskeyRegistration: (any ASCredentialRequest)?
    private var isOneTimeCodeOnly = false
    private var isPasskeyPicker = false
    private var searchQuery = ""
    private var isAuthenticated = false
    private var isAuthInProgress = false
    private var didTriggerInitialAuth = false

    private let searchBar = UISearchBar()
    private let tableView = UITableView(frame: .zero, style: .insetGrouped)
    private let emptyLabel = UILabel()
    private let lockOverlayView = UIView()
    private let lockStatusLabel = UILabel()
    private let lockUnlockButton = UIButton(type: .system)

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        setupUI()
        allEntries = AutofillSharedStore.load()
        filteredEntries = allEntries
        tableView.reloadData()
        updateEmptyState()
        updateLockOverlay()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        if !isAuthenticated && !didTriggerInitialAuth {
            didTriggerInitialAuth = true
            triggerBiometricUnlock()
        }
    }

    private func setupUI() {
        let navBar = UINavigationBar()
        navBar.translatesAutoresizingMaskIntoConstraints = false
        let navItem = UINavigationItem(title: "LocalVault")
        navItem.rightBarButtonItem = UIBarButtonItem(
            title: "Annuler",
            style: .plain,
            target: self,
            action: #selector(cancelTapped)
        )
        navBar.items = [navItem]

        searchBar.translatesAutoresizingMaskIntoConstraints = false
        searchBar.placeholder = "Rechercher dans LocalVault"
        searchBar.searchBarStyle = .minimal
        searchBar.delegate = self

        tableView.translatesAutoresizingMaskIntoConstraints = false
        tableView.dataSource = self
        tableView.delegate = self
        tableView.register(UITableViewCell.self, forCellReuseIdentifier: "cell")

        emptyLabel.translatesAutoresizingMaskIntoConstraints = false
        emptyLabel.text = "Ouvrez LocalVault une fois pour préparer le remplissage automatique."
        emptyLabel.textAlignment = .center
        emptyLabel.numberOfLines = 0
        emptyLabel.textColor = .secondaryLabel
        emptyLabel.font = .preferredFont(forTextStyle: .callout)

        lockOverlayView.translatesAutoresizingMaskIntoConstraints = false
        lockOverlayView.backgroundColor = .systemGroupedBackground

        let lockIcon = UIImageView(image: UIImage(systemName: "faceid"))
        lockIcon.translatesAutoresizingMaskIntoConstraints = false
        lockIcon.tintColor = .systemBlue
        lockIcon.contentMode = .scaleAspectFit

        let lockTitle = UILabel()
        lockTitle.translatesAutoresizingMaskIntoConstraints = false
        lockTitle.text = "LocalVault est verrouillé"
        lockTitle.font = .systemFont(ofSize: 20, weight: .bold)
        lockTitle.textAlignment = .center

        lockStatusLabel.translatesAutoresizingMaskIntoConstraints = false
        lockStatusLabel.text = "Déverrouillez avec Face ID pour remplir vos identifiants."
        lockStatusLabel.font = .preferredFont(forTextStyle: .callout)
        lockStatusLabel.textColor = .secondaryLabel
        lockStatusLabel.textAlignment = .center
        lockStatusLabel.numberOfLines = 0

        var btnConfig = UIButton.Configuration.filled()
        btnConfig.title = "Déverrouiller avec Face ID"
        btnConfig.image = UIImage(systemName: "faceid")
        btnConfig.imagePadding = 8
        btnConfig.cornerStyle = .large
        btnConfig.contentInsets = NSDirectionalEdgeInsets(top: 14, leading: 22, bottom: 14, trailing: 22)
        lockUnlockButton.configuration = btnConfig
        lockUnlockButton.translatesAutoresizingMaskIntoConstraints = false
        lockUnlockButton.addTarget(self, action: #selector(unlockButtonTapped), for: .touchUpInside)

        let lockStack = UIStackView(arrangedSubviews: [lockIcon, lockTitle, lockStatusLabel, lockUnlockButton])
        lockStack.translatesAutoresizingMaskIntoConstraints = false
        lockStack.axis = .vertical
        lockStack.alignment = .center
        lockStack.spacing = 14
        lockStack.setCustomSpacing(22, after: lockStatusLabel)
        lockOverlayView.addSubview(lockStack)

        view.addSubview(navBar)
        view.addSubview(searchBar)
        view.addSubview(tableView)
        view.addSubview(emptyLabel)
        view.addSubview(lockOverlayView)

        NSLayoutConstraint.activate([
            navBar.topAnchor.constraint(equalTo: view.safeAreaLayoutGuide.topAnchor),
            navBar.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            navBar.trailingAnchor.constraint(equalTo: view.trailingAnchor),

            searchBar.topAnchor.constraint(equalTo: navBar.bottomAnchor),
            searchBar.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 8),
            searchBar.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -8),

            tableView.topAnchor.constraint(equalTo: searchBar.bottomAnchor),
            tableView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            tableView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            tableView.bottomAnchor.constraint(equalTo: view.bottomAnchor),

            emptyLabel.centerYAnchor.constraint(equalTo: tableView.centerYAnchor),
            emptyLabel.leadingAnchor.constraint(equalTo: view.leadingAnchor, constant: 28),
            emptyLabel.trailingAnchor.constraint(equalTo: view.trailingAnchor, constant: -28),

            lockOverlayView.topAnchor.constraint(equalTo: navBar.bottomAnchor),
            lockOverlayView.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            lockOverlayView.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            lockOverlayView.bottomAnchor.constraint(equalTo: view.bottomAnchor),

            lockIcon.widthAnchor.constraint(equalToConstant: 52),
            lockIcon.heightAnchor.constraint(equalToConstant: 52),

            lockStack.centerYAnchor.constraint(equalTo: lockOverlayView.centerYAnchor, constant: -16),
            lockStack.leadingAnchor.constraint(equalTo: lockOverlayView.leadingAnchor, constant: 28),
            lockStack.trailingAnchor.constraint(equalTo: lockOverlayView.trailingAnchor, constant: -28),
        ])
    }

    private func updateLockOverlay() {
        lockOverlayView.isHidden = isAuthenticated
        searchBar.isHidden = !isAuthenticated
        tableView.isHidden = !isAuthenticated
        emptyLabel.isHidden = !isAuthenticated || (isPasskeyPicker ? !filteredPasskeys.isEmpty : !allEntries.isEmpty)
    }

    @objc private func unlockButtonTapped() {
        triggerBiometricUnlock()
    }

    @objc private func cancelTapped() {
        cancelRequest(.userCanceled)
    }

    private enum DeliveryKind {
        case password
        case oneTimeCode
    }

    private func resetSessionAuth() {
        isAuthenticated = false
        didTriggerInitialAuth = false
        lockStatusLabel.text = "Déverrouillez avec Face ID pour remplir vos identifiants."
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        resetSessionAuth()
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = false
        isPasskeyPicker = false
        activePasskeyParams = nil
        allEntries = AutofillSharedStore.load()
        suggestedEntries = filter(entries: allEntries, serviceIdentifiers: serviceIdentifiers)
        applySearchFilter()
        updateLockOverlay()
    }

    @available(iOS 17.0, *)
    override func prepareCredentialList(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        requestParameters: ASPasskeyCredentialRequestParameters
    ) {
        resetSessionAuth()
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = false
        isPasskeyPicker = true
        activePasskeyParams = requestParameters
        let rp = requestParameters.relyingPartyIdentifier.lowercased()
        let allowed = Set(requestParameters.allowedCredentials.map { PasskeyCrypto.encodeBase64Url($0) })
        allPasskeys = AutofillSharedStore.loadPasskeys().filter { pk in
            let pkRp = pk.rpId.lowercased()
            guard pkRp == rp else { return false }
            if !allowed.isEmpty && !allowed.contains(pk.credentialId) {
                return false
            }
            return true
        }
        filteredPasskeys = allPasskeys
        applySearchFilter()
        updateLockOverlay()
    }

    @available(iOS 18.0, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        resetSessionAuth()
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = true
        isPasskeyPicker = false
        activePasskeyParams = nil
        allEntries = AutofillSharedStore.load().filter { $0.totpSecret != nil }
        suggestedEntries = filter(entries: allEntries, serviceIdentifiers: serviceIdentifiers)
        applySearchFilter()
        updateLockOverlay()
    }

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        // Require interactive biometric check so secrets are never filled without Face ID / passcode.
        cancelRequest(.userInteractionRequired)
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
        resetSessionAuth()
        pendingCredentialRequest = credentialRequest
        pendingPasskeyRegistration = nil
        updateLockOverlay()
        if isViewLoaded && view.window != nil && !didTriggerInitialAuth {
            didTriggerInitialAuth = true
            triggerBiometricUnlock()
        }
    }

    @available(iOS 17.0, *)
    override func prepareInterface(forPasskeyRegistration registrationRequest: any ASCredentialRequest) {
        resetSessionAuth()
        pendingPasskeyRegistration = registrationRequest
        pendingCredentialRequest = nil
        updateLockOverlay()
        if isViewLoaded && view.window != nil && !didTriggerInitialAuth {
            didTriggerInitialAuth = true
            triggerBiometricUnlock()
        }
    }

    private func triggerBiometricUnlock() {
        guard !isAuthInProgress else { return }
        if isAuthenticated {
            handlePostUnlock()
            return
        }
        isAuthInProgress = true
        let reason = biometricReasonForCurrentRequest()
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            isAuthInProgress = false
            lockStatusLabel.text = "Activez Face ID ou un code sur cet iPhone pour déverrouiller LocalVault."
            return
        }
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { [weak self] success, error in
            DispatchQueue.main.async {
                guard let self else { return }
                self.isAuthInProgress = false
                if success {
                    self.isAuthenticated = true
                    self.handlePostUnlock()
                } else {
                    if let laError = error as? LAError, laError.code == .biometryNotAvailable {
                        self.lockStatusLabel.text = "Face ID n'est pas autorisé pour LocalVault. Vérifiez Réglages iOS > LocalVault."
                    } else {
                        self.lockStatusLabel.text = "Authentification annulée. Appuyez sur le bouton pour réessayer."
                    }
                    self.updateLockOverlay()
                }
            }
        }
    }

    private func biometricReasonForCurrentRequest() -> String {
        if #available(iOS 17.0, *),
           let reg = pendingPasskeyRegistration as? ASPasskeyCredentialRequest,
           let identity = reg.credentialIdentity as? ASPasskeyCredentialIdentity
        {
            return "Enregistrer une clé d'accès pour \(identity.relyingPartyIdentifier) dans LocalVault"
        }
        if #available(iOS 17.0, *),
           let pkReq = pendingCredentialRequest as? ASPasskeyCredentialRequest
        {
            let passkeys = AutofillSharedStore.loadPasskeys()
            if let matched = matchPasskey(identity: pkReq.credentialIdentity, in: passkeys) {
                return "Déverrouillez LocalVault pour utiliser votre clé d'accès \(matched.rpId)"
            }
        }
        if let req = pendingCredentialRequest {
            allEntries = AutofillSharedStore.load()
            if let entry = match(identity: req.credentialIdentity) {
                return "Déverrouillez LocalVault pour remplir \(entry.title)"
            }
        }
        return "Déverrouillez LocalVault pour accéder à vos identifiants"
    }

    private func handlePostUnlock() {
        updateLockOverlay()
        if pendingCredentialRequest != nil {
            completePendingCredentialRequest()
        } else if #available(iOS 17.0, *), pendingPasskeyRegistration != nil {
            completePendingPasskeyRegistration()
        }
    }

    private func completePendingCredentialRequest() {
        guard let credentialRequest = pendingCredentialRequest else { return }
        pendingCredentialRequest = nil
        if #available(iOS 17.0, *), let pkRequest = credentialRequest as? ASPasskeyCredentialRequest {
            let passkeys = AutofillSharedStore.loadPasskeys()
            guard let matched = matchPasskey(identity: pkRequest.credentialIdentity, in: passkeys) else {
                cancelRequest(.credentialIdentityNotFound)
                return
            }
            deliverPasskeyAssertion(passkey: matched, clientDataHash: pkRequest.clientDataHash)
            return
        }

        allEntries = AutofillSharedStore.load()
        guard let entry = match(identity: credentialRequest.credentialIdentity) else {
            cancelRequest(.credentialIdentityNotFound)
            return
        }
        let kind: DeliveryKind
        if #available(iOS 18.0, *), credentialRequest.type == .oneTimeCode {
            kind = .oneTimeCode
        } else {
            kind = .password
        }
        deliver(entry: entry, kind: kind)
    }

    @available(iOS 17.0, *)
    private func completePendingPasskeyRegistration() {
        guard let registrationRequest = pendingPasskeyRegistration,
              let pkRequest = registrationRequest as? ASPasskeyCredentialRequest,
              let identity = pkRequest.credentialIdentity as? ASPasskeyCredentialIdentity
        else {
            pendingPasskeyRegistration = nil
            cancelRequest(.failed)
            return
        }
        pendingPasskeyRegistration = nil
        let rpId = identity.relyingPartyIdentifier
        let userName = identity.userName
        let userHandle = identity.userHandle
        guard let created = PasskeyCrypto.createPasskey(
            rpId: rpId,
            rpName: rpId,
            userName: userName,
            userDisplayName: userName,
            userHandle: userHandle
        ) else {
            cancelRequest(.failed)
            return
        }
        AutofillSharedStore.appendPendingPasskey(created.passkey)
        let credential = ASPasskeyRegistrationCredential(
            relyingParty: rpId,
            clientDataHash: pkRequest.clientDataHash,
            credentialID: created.credentialID,
            attestationObject: created.attestationObject
        )
        extensionContext.completeRegistrationRequest(using: credential, completionHandler: nil)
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

    @available(iOS 17.0, *)
    private func deliverPasskeyAssertion(passkey: AutofillPasskey, clientDataHash: Data) {
        guard let signed = PasskeyCrypto.signAssertion(passkey: passkey, clientDataHash: clientDataHash) else {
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

    @available(iOS 17.0, *)
    private func matchPasskey(identity: any ASCredentialIdentity, in list: [AutofillPasskey]) -> AutofillPasskey? {
        if let rec = identity.recordIdentifier,
           let found = list.first(where: { $0.credentialId == rec })
        {
            return found
        }
        if let pkIdent = identity as? ASPasskeyCredentialIdentity {
            let targetId = PasskeyCrypto.encodeBase64Url(pkIdent.credentialID)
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

    private func authenticateAndDeliver(entry: AutofillEntry, kind: DeliveryKind) {
        if isAuthenticated {
            deliver(entry: entry, kind: kind)
            return
        }
        let context = LAContext()
        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            cancelRequest(.failed)
            return
        }
        context.evaluatePolicy(
            .deviceOwnerAuthentication,
            localizedReason: "Déverrouillez LocalVault pour remplir \(entry.title)"
        ) { [weak self] success, _ in
            DispatchQueue.main.async {
                guard let self else { return }
                if success {
                    self.isAuthenticated = true
                    self.deliver(entry: entry, kind: kind)
                } else {
                    self.cancelRequest(.userCanceled)
                }
            }
        }
    }

    private func deliver(entry: AutofillEntry, kind: DeliveryKind) {
        switch kind {
        case .oneTimeCode:
            if #available(iOS 18.0, *),
               let uri = entry.totpSecret,
               let code = TotpCode.current(uri: uri)
            {
                extensionContext.completeOneTimeCodeRequest(
                    using: ASOneTimeCodeCredential(code: code),
                    completionHandler: nil
                )
            } else {
                cancelRequest(.credentialIdentityNotFound)
            }
        case .password:
            extensionContext.completeRequest(
                withSelectedCredential: ASPasswordCredential(user: entry.username, password: entry.password),
                completionHandler: nil
            )
        }
    }

    private func filter(
        entries: [AutofillEntry],
        serviceIdentifiers: [ASCredentialServiceIdentifier]
    ) -> [AutofillEntry] {
        guard !serviceIdentifiers.isEmpty else { return [] }
        return entries.filter { entry in
            serviceIdentifiers.contains { ident in
                domainMatches(serviceIdentifier: ident, entryDomain: entry.domain)
            }
        }
    }

    private func match(identity: any ASCredentialIdentity) -> AutofillEntry? {
        if let rec = identity.recordIdentifier, let found = allEntries.first(where: { $0.id == rec }) {
            return found
        }
        return allEntries.first { entry in
            domainMatches(serviceIdentifier: identity.serviceIdentifier, entryDomain: entry.domain)
                && (identity.user.isEmpty || entry.username == identity.user)
        }
    }

    private func domainMatches(
        serviceIdentifier: ASCredentialServiceIdentifier,
        entryDomain: String
    ) -> Bool {
        let target = normalizeDomain(entryDomain)
        let host = normalizeServiceHost(serviceIdentifier)
        guard !target.isEmpty, !host.isEmpty, target.contains("."), host.contains(".") else {
            return false
        }
        return host == target || host.hasSuffix("." + target)
    }

    private func normalizeServiceHost(_ identifier: ASCredentialServiceIdentifier) -> String {
        let raw = identifier.identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        if identifier.type == .URL, let url = URL(string: raw), let host = url.host {
            return normalizeDomain(host)
        }
        if let url = URL(string: raw), let host = url.host {
            return normalizeDomain(host)
        }
        return normalizeDomain(raw)
    }

    private func normalizeDomain(_ raw: String) -> String {
        var cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let slash = cleaned.firstIndex(of: "/") {
            cleaned = String(cleaned[..<slash])
        }
        if let colon = cleaned.firstIndex(of: ":") {
            cleaned = String(cleaned[..<colon])
        }
        if cleaned.hasPrefix("www.") {
            cleaned = String(cleaned.dropFirst(4))
        }
        return cleaned
    }

    private func applySearchFilter() {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if isPasskeyPicker {
            if q.isEmpty {
                filteredPasskeys = allPasskeys
            } else {
                filteredPasskeys = allPasskeys.filter { pk in
                    pk.title.lowercased().contains(q)
                        || pk.userName.lowercased().contains(q)
                        || pk.rpId.lowercased().contains(q)
                }
            }
            tableView.reloadData()
            updateEmptyState()
            return
        }
        if q.isEmpty {
            filteredEntries = allEntries
        } else {
            filteredEntries = allEntries.filter { entry in
                entry.title.lowercased().contains(q)
                    || entry.username.lowercased().contains(q)
                    || entry.domain.lowercased().contains(q)
            }
        }
        tableView.reloadData()
        updateEmptyState()
    }

    private func updateEmptyState() {
        if isPasskeyPicker {
            emptyLabel.text = "Aucune clé d'accès LocalVault pour ce site."
            emptyLabel.isHidden = !isAuthenticated || !filteredPasskeys.isEmpty
        } else {
            emptyLabel.text = "Ouvrez LocalVault une fois pour préparer le remplissage automatique."
            emptyLabel.isHidden = !isAuthenticated || !allEntries.isEmpty
        }
    }

    private func cancelRequest(_ code: ASExtensionError.Code) {
        extensionContext.cancelRequest(
            withError: NSError(domain: ASExtensionErrorDomain, code: code.rawValue)
        )
    }

    // MARK: - UISearchBarDelegate

    func searchBar(_ searchBar: UISearchBar, textDidChange searchText: String) {
        searchQuery = searchText
        applySearchFilter()
    }

    // MARK: - UITableViewDataSource / Delegate

    func numberOfSections(in tableView: UITableView) -> Int {
        if isPasskeyPicker { return 1 }
        return searchQuery.isEmpty && !suggestedEntries.isEmpty ? 2 : 1
    }

    func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        if isPasskeyPicker {
            return filteredPasskeys.isEmpty ? nil : "Clés d'accès LocalVault"
        }
        if searchQuery.isEmpty && !suggestedEntries.isEmpty {
            return section == 0 ? "Suggestions pour ce site" : "Tous les identifiants"
        }
        return filteredEntries.isEmpty ? nil : "Identifiants LocalVault"
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        if isPasskeyPicker {
            return filteredPasskeys.count
        }
        if searchQuery.isEmpty && !suggestedEntries.isEmpty && section == 0 {
            return suggestedEntries.count
        }
        return filteredEntries.count
    }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "cell", for: indexPath)
        if isPasskeyPicker {
            let pk = filteredPasskeys[indexPath.row]
            var config = cell.defaultContentConfiguration()
            config.text = pk.userName.isEmpty ? pk.title : pk.userName
            config.secondaryText = pk.rpId
            config.image = UIImage(systemName: "person.badge.key.fill")
            cell.contentConfiguration = config
            cell.accessoryType = .disclosureIndicator
            return cell
        }
        let entry = entryFor(indexPath)
        var config = cell.defaultContentConfiguration()
        config.text = entry.title
        config.secondaryText = entry.username.isEmpty ? entry.domain : entry.username
        config.image = UIImage(systemName: isOneTimeCodeOnly ? "timer" : "key.fill")
        cell.contentConfiguration = config
        cell.accessoryType = .disclosureIndicator
        return cell
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        if isPasskeyPicker {
            let pk = filteredPasskeys[indexPath.row]
            if #available(iOS 17.0, *),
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
        let entry = entryFor(indexPath)
        authenticateAndDeliver(entry: entry, kind: isOneTimeCodeOnly ? .oneTimeCode : .password)
    }

    private func entryFor(_ indexPath: IndexPath) -> AutofillEntry {
        if searchQuery.isEmpty && !suggestedEntries.isEmpty && indexPath.section == 0 {
            return suggestedEntries[indexPath.row]
        }
        return filteredEntries[indexPath.row]
    }
}

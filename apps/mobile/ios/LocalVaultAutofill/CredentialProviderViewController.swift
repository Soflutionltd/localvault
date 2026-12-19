import AuthenticationServices
import LocalAuthentication
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController,
    UITableViewDataSource, UITableViewDelegate, UISearchBarDelegate
{
    private var allEntries: [AutofillEntry] = []
    private var suggestedEntries: [AutofillEntry] = []
    private var filteredEntries: [AutofillEntry] = []
    private var usageStats: [String: AutofillUsageStat] = [:]
    private var allPasskeys: [AutofillPasskey] = []
    private var filteredPasskeys: [AutofillPasskey] = []
    private var activePasskeyParams: Any?
    private var pendingCredentialRequest: (any ASCredentialRequest)?
    private var pendingPasskeyRegistration: (any ASCredentialRequest)?
    private var isOneTimeCodeOnly = false
    private var isTextInsertMode = false
    private var isPasskeyPicker = false
    private var assertionSubmitted = false
    private var hasPreparedMode = false
    private var searchQuery = ""
    private var isAuthenticated = false
    private var isAuthInProgress = false
    private var didCompleteAutoAuthAttempt = false
    private var autoAuthRetryCount = 0
    private var activeAuthContext: LAContext?
    private var pendingAutoAuthWorkItem: DispatchWorkItem?
    private var totpRefreshTimer: Timer?

    private let navItem = UINavigationItem(title: "LocalVault")
    private let searchBar = UISearchBar()
    private let tableView = UITableView(frame: .zero, style: .insetGrouped)
    private let emptyLabel = UILabel()
    private let lockOverlayView = UIView()
    private let lockIconView = UIImageView(image: UIImage(systemName: "faceid"))
    private let lockStatusLabel = UILabel()
    private let lockUnlockButton = UIButton(type: .system)

    deinit {
        NotificationCenter.default.removeObserver(self)
        pendingAutoAuthWorkItem?.cancel()
        activeAuthContext?.invalidate()
        totpRefreshTimer?.invalidate()
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        setupUI()
        NotificationCenter.default.addObserver(
            self,
            selector: #selector(extensionHostDidBecomeActive),
            name: .NSExtensionHostDidBecomeActive,
            object: nil
        )
        if !hasPreparedMode {
            allEntries = AutofillSharedStore.load()
            usageStats = AutofillSharedStore.loadUsage()
            filteredEntries = AutofillSearch.rank(allEntries, query: "", usage: usageStats)
        }
        applySearchFilter()
        updateLockOverlay()
        updateNavTitle()
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        scheduleAutomaticBiometricUnlock(delay: 0.22)
        updateTotpRefreshTimer()
    }

    override func viewWillDisappear(_ animated: Bool) {
        super.viewWillDisappear(animated)
        pendingAutoAuthWorkItem?.cancel()
        pendingAutoAuthWorkItem = nil
        activeAuthContext?.invalidate()
        activeAuthContext = nil
        totpRefreshTimer?.invalidate()
        totpRefreshTimer = nil
        isAuthInProgress = false
    }

    @objc private func extensionHostDidBecomeActive() {
        scheduleAutomaticBiometricUnlock(delay: 0.15)
    }

    private func setupUI() {
        let navBar = UINavigationBar()
        navBar.translatesAutoresizingMaskIntoConstraints = false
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
        tableView.keyboardDismissMode = .onDrag
        tableView.rowHeight = UITableView.automaticDimension
        tableView.estimatedRowHeight = 62
        tableView.separatorInset = UIEdgeInsets(top: 0, left: 66, bottom: 0, right: 0)
        tableView.register(AutofillCredentialCell.self, forCellReuseIdentifier: AutofillCredentialCell.reuseId)

        emptyLabel.translatesAutoresizingMaskIntoConstraints = false
        emptyLabel.text = "Ouvrez LocalVault une fois pour préparer le remplissage automatique."
        emptyLabel.textAlignment = .center
        emptyLabel.numberOfLines = 0
        emptyLabel.textColor = .secondaryLabel
        emptyLabel.font = .preferredFont(forTextStyle: .callout)

        lockOverlayView.translatesAutoresizingMaskIntoConstraints = false
        lockOverlayView.backgroundColor = .systemGroupedBackground

        let lockBrandBadge = UIView()
        lockBrandBadge.translatesAutoresizingMaskIntoConstraints = false
        lockBrandBadge.backgroundColor = UIColor(red: 0.0, green: 0.443, blue: 0.89, alpha: 1.0)
        lockBrandBadge.layer.cornerRadius = 18
        lockBrandBadge.layer.cornerCurve = .continuous

        let lockShieldIcon = UIImageView(image: UIImage(systemName: "shield.lefthalf.filled.badge.checkmark"))
        lockShieldIcon.translatesAutoresizingMaskIntoConstraints = false
        lockShieldIcon.tintColor = .white
        lockShieldIcon.contentMode = .scaleAspectFit
        lockBrandBadge.addSubview(lockShieldIcon)

        let lockBrandName = UILabel()
        lockBrandName.translatesAutoresizingMaskIntoConstraints = false
        lockBrandName.text = "LocalVault"
        lockBrandName.font = .systemFont(ofSize: 22, weight: .bold)
        lockBrandName.textAlignment = .center

        lockIconView.translatesAutoresizingMaskIntoConstraints = false
        lockIconView.tintColor = .systemBlue
        lockIconView.contentMode = .scaleAspectFit

        let lockTitle = UILabel()
        lockTitle.translatesAutoresizingMaskIntoConstraints = false
        lockTitle.text = "Coffre verrouillé"
        lockTitle.font = .systemFont(ofSize: 17, weight: .semibold)
        lockTitle.textColor = .secondaryLabel
        lockTitle.textAlignment = .center

        lockStatusLabel.translatesAutoresizingMaskIntoConstraints = false
        lockStatusLabel.text = "Vérification avec Face ID…"
        lockStatusLabel.font = .preferredFont(forTextStyle: .callout)
        lockStatusLabel.textColor = .secondaryLabel
        lockStatusLabel.textAlignment = .center
        lockStatusLabel.numberOfLines = 0

        configureUnlockButton()
        lockUnlockButton.translatesAutoresizingMaskIntoConstraints = false
        lockUnlockButton.isHidden = true
        lockUnlockButton.addTarget(self, action: #selector(unlockButtonTapped), for: .touchUpInside)

        let lockStack = UIStackView(arrangedSubviews: [lockBrandBadge, lockBrandName, lockIconView, lockTitle, lockStatusLabel, lockUnlockButton])
        lockStack.translatesAutoresizingMaskIntoConstraints = false
        lockStack.axis = .vertical
        lockStack.alignment = .center
        lockStack.spacing = 10
        lockStack.setCustomSpacing(18, after: lockBrandName)
        lockStack.setCustomSpacing(20, after: lockStatusLabel)
        lockOverlayView.addSubview(lockStack)

        NSLayoutConstraint.activate([
            lockBrandBadge.widthAnchor.constraint(equalToConstant: 64),
            lockBrandBadge.heightAnchor.constraint(equalToConstant: 64),
            lockShieldIcon.centerXAnchor.constraint(equalTo: lockBrandBadge.centerXAnchor),
            lockShieldIcon.centerYAnchor.constraint(equalTo: lockBrandBadge.centerYAnchor),
            lockShieldIcon.widthAnchor.constraint(equalToConstant: 34),
            lockShieldIcon.heightAnchor.constraint(equalToConstant: 34),
        ])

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

            lockIconView.widthAnchor.constraint(equalToConstant: 52),
            lockIconView.heightAnchor.constraint(equalToConstant: 52),

            lockStack.centerYAnchor.constraint(equalTo: lockOverlayView.centerYAnchor, constant: -16),
            lockStack.leadingAnchor.constraint(equalTo: lockOverlayView.leadingAnchor, constant: 28),
            lockStack.trailingAnchor.constraint(equalTo: lockOverlayView.trailingAnchor, constant: -28),
        ])
    }

    private func configureUnlockButton() {
        var btnConfig = UIButton.Configuration.filled()
        btnConfig.title = "Déverrouiller avec le code"
        btnConfig.image = UIImage(systemName: "lock.fill")
        btnConfig.imagePadding = 8
        btnConfig.cornerStyle = .large
        btnConfig.contentInsets = NSDirectionalEdgeInsets(top: 14, leading: 22, bottom: 14, trailing: 22)
        lockUnlockButton.configuration = btnConfig
    }

    private func makeBrandTitleView(title: String) -> UIView {
        let badge = UIView()
        badge.translatesAutoresizingMaskIntoConstraints = false
        badge.backgroundColor = UIColor(red: 0.0, green: 0.443, blue: 0.89, alpha: 1.0)
        badge.layer.cornerRadius = 6
        badge.layer.cornerCurve = .continuous

        let icon = UIImageView(image: UIImage(systemName: "key.fill"))
        icon.translatesAutoresizingMaskIntoConstraints = false
        icon.tintColor = .white
        icon.contentMode = .scaleAspectFit
        badge.addSubview(icon)

        let label = UILabel()
        label.text = title
        label.font = .systemFont(ofSize: 16.5, weight: .bold)
        label.textColor = .label

        let stack = UIStackView(arrangedSubviews: [badge, label])
        stack.axis = .horizontal
        stack.alignment = .center
        stack.spacing = 7

        NSLayoutConstraint.activate([
            badge.widthAnchor.constraint(equalToConstant: 22),
            badge.heightAnchor.constraint(equalToConstant: 22),
            icon.centerXAnchor.constraint(equalTo: badge.centerXAnchor),
            icon.centerYAnchor.constraint(equalTo: badge.centerYAnchor),
            icon.widthAnchor.constraint(equalToConstant: 13),
            icon.heightAnchor.constraint(equalToConstant: 13),
        ])
        return stack
    }

    private func updateNavTitle() {
        if isOneTimeCodeOnly {
            navItem.title = "LocalVault · 2FA"
            navItem.titleView = makeBrandTitleView(title: "LocalVault · 2FA")
            searchBar.placeholder = "Rechercher un code 2FA"
        } else if isTextInsertMode {
            navItem.title = "LocalVault"
            navItem.titleView = makeBrandTitleView(title: "LocalVault")
            searchBar.placeholder = "Rechercher dans LocalVault"
        } else if isPasskeyPicker {
            navItem.title = "LocalVault · Passkeys"
            navItem.titleView = makeBrandTitleView(title: "LocalVault · Passkeys")
            searchBar.placeholder = "Rechercher une clé d'accès"
        } else {
            navItem.title = "LocalVault"
            navItem.titleView = makeBrandTitleView(title: "LocalVault")
            searchBar.placeholder = "Rechercher dans LocalVault"
        }
    }

    private func updateTotpRefreshTimer() {
        totpRefreshTimer?.invalidate()
        totpRefreshTimer = nil
        guard isAuthenticated, (isOneTimeCodeOnly || isTextInsertMode) else { return }
        let timer = Timer(timeInterval: 1.0, repeats: true) { [weak self] _ in
            guard let self, self.isViewLoaded else { return }
            self.tableView.reloadData()
        }
        RunLoop.main.add(timer, forMode: .common)
        totpRefreshTimer = timer
    }

    private func updateLockOverlay() {
        guard isViewLoaded else { return }
        lockOverlayView.isHidden = isAuthenticated
        searchBar.isHidden = !isAuthenticated
        tableView.isHidden = !isAuthenticated
        updateEmptyState()
        updateTotpRefreshTimer()
    }

    @objc private func unlockButtonTapped() {
        triggerDevicePasscodeOrFallbackUnlock()
    }

    @objc private func cancelTapped() {
        cancelRequest(.userCanceled)
    }

    private enum DeliveryKind {
        case password
        case oneTimeCode
        case textInsert
    }

    private func hasValidTotp(_ entry: AutofillEntry) -> Bool {
        guard let raw = entry.totpSecret else { return false }
        return TotpCode.current(uri: raw) != nil
    }

    private func formattedTotpCode(for entry: AutofillEntry) -> String? {
        guard let raw = entry.totpSecret, let code = TotpCode.current(uri: raw) else { return nil }
        if code.count == 6 {
            let idx = code.index(code.startIndex, offsetBy: 3)
            return "\(code[..<idx]) \(code[idx...])"
        }
        return code
    }

    private func resetSessionAuth() {
        assertionSubmitted = false
        activePasskeyParams = nil
        isPasskeyPicker = false
        allPasskeys = []
        filteredPasskeys = []
        searchBar.text = ""
        pendingAutoAuthWorkItem?.cancel()
        pendingAutoAuthWorkItem = nil
        activeAuthContext?.invalidate()
        activeAuthContext = nil
        totpRefreshTimer?.invalidate()
        totpRefreshTimer = nil
        isAuthenticated = false
        isAuthInProgress = false
        didCompleteAutoAuthAttempt = false
        autoAuthRetryCount = 0
        lockIconView.image = UIImage(systemName: "faceid")
        lockStatusLabel.text = "Vérification avec Face ID…"
        lockUnlockButton.isHidden = true
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        resetSessionAuth()
        hasPreparedMode = true
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = false
        isTextInsertMode = false
        isPasskeyPicker = false
        activePasskeyParams = nil
        allEntries = AutofillSharedStore.load()
        usageStats = AutofillSharedStore.loadUsage()
        suggestedEntries = filter(entries: allEntries, serviceIdentifiers: serviceIdentifiers)
        updateNavTitle()
        applySearchFilter()
        updateLockOverlay()
        scheduleAutomaticBiometricUnlock(delay: 0.22)
    }

    @available(iOS 17.0, *)
    override func prepareCredentialList(
        for serviceIdentifiers: [ASCredentialServiceIdentifier],
        requestParameters: ASPasskeyCredentialRequestParameters
    ) {
        resetSessionAuth()
        hasPreparedMode = true
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = false
        isTextInsertMode = false
        isPasskeyPicker = true
        activePasskeyParams = requestParameters
        allPasskeys = PasskeyCrypto.matching(AutofillSharedStore.loadPasskeys(),
            rp: requestParameters.relyingPartyIdentifier, allowed: Set(requestParameters.allowedCredentials))
        filteredPasskeys = allPasskeys
        updateNavTitle()
        applySearchFilter()
        updateLockOverlay()
        scheduleAutomaticBiometricUnlock(delay: 0.22)
    }

    @available(iOS 18.0, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        resetSessionAuth()
        hasPreparedMode = true
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = true
        isTextInsertMode = false
        isPasskeyPicker = false
        activePasskeyParams = nil
        allEntries = AutofillSharedStore.load().filter { hasValidTotp($0) }
        usageStats = AutofillSharedStore.loadUsage()
        suggestedEntries = filter(entries: allEntries, serviceIdentifiers: serviceIdentifiers)
        updateNavTitle()
        applySearchFilter()
        updateLockOverlay()
        scheduleAutomaticBiometricUnlock(delay: 0.22)
    }

    @available(iOS 18.0, *)
    override func prepareInterfaceForUserChoosingTextToInsert() {
        resetSessionAuth()
        hasPreparedMode = true
        pendingCredentialRequest = nil
        pendingPasskeyRegistration = nil
        isOneTimeCodeOnly = false
        isTextInsertMode = true
        isPasskeyPicker = false
        activePasskeyParams = nil
        let loaded = AutofillSharedStore.load()
        usageStats = AutofillSharedStore.loadUsage()
        let withTotp = loaded.filter { hasValidTotp($0) }
        allEntries = loaded
        // Surface all TOTP entries sorted by recency (so the account just used to sign in
        // appears at the very top of the sheet with its live 6-digit code).
        suggestedEntries = deduplicateById(
            withTotp.sorted { AutofillSearch.compareSuggestions($0, $1, usage: usageStats) }
        )
        updateNavTitle()
        applySearchFilter()
        updateLockOverlay()
        scheduleAutomaticBiometricUnlock(delay: 0.22)
    }

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        // Apple does not automatically gate headless passkey assertions with Face ID, so keep
        // interactive biometric verification mandatory for passkeys.
        if #available(iOS 17.0, *), credentialRequest is ASPasskeyCredentialRequest {
            cancelRequest(.userInteractionRequired)
            return
        }

        // For QuickType password and TOTP suggestions, iOS performs native inline Face ID right
        // above the keyboard before accepting the credential, so we complete directly without
        // presenting an extra modal sheet.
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

    override func provideCredentialWithoutUserInteraction(for credentialIdentity: ASPasswordCredentialIdentity) {
        allEntries = AutofillSharedStore.load()
        guard let entry = match(identity: credentialIdentity) else {
            cancelRequest(.credentialIdentityNotFound)
            return
        }
        deliver(entry: entry, kind: .password)
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
        resetSessionAuth()
        hasPreparedMode = true
        pendingCredentialRequest = credentialRequest
        pendingPasskeyRegistration = nil
        updateLockOverlay()
        scheduleAutomaticBiometricUnlock(delay: 0.22)
    }

    @available(iOS 17.0, *)
    override func prepareInterface(forPasskeyRegistration registrationRequest: any ASCredentialRequest) {
        resetSessionAuth()
        hasPreparedMode = true
        pendingPasskeyRegistration = registrationRequest
        pendingCredentialRequest = nil
        updateLockOverlay()
        scheduleAutomaticBiometricUnlock(delay: 0.22)
    }

    private func scheduleAutomaticBiometricUnlock(delay: TimeInterval) {
        guard !isAuthenticated, !isAuthInProgress, !didCompleteAutoAuthAttempt else { return }
        guard isViewLoaded, view.window != nil else { return }
        pendingAutoAuthWorkItem?.cancel()
        let work = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.pendingAutoAuthWorkItem = nil
            guard !self.isAuthenticated, !self.isAuthInProgress, !self.didCompleteAutoAuthAttempt else {
                return
            }
            guard self.isViewLoaded, self.view.window != nil else { return }
            self.triggerAutomaticBiometricUnlock()
        }
        pendingAutoAuthWorkItem = work
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: work)
    }

    private func triggerAutomaticBiometricUnlock() {
        guard !isAuthInProgress else { return }
        if isAuthenticated {
            handlePostUnlock()
            return
        }
        isAuthInProgress = true
        lockUnlockButton.isHidden = true
        lockStatusLabel.text = "Vérification avec Face ID…"

        let reason = biometricReasonForCurrentRequest()
        let context = LAContext()
        // Hide the inline fallback during the biometric attempt so iOS shows the standard
        // Face ID prompt with its built-in "Réessayer Face ID" second chance first.
        context.localizedFallbackTitle = ""
        activeAuthContext = context

        var bioError: NSError?
        if context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &bioError) {
            context.evaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, localizedReason: reason) { [weak self] success, error in
                DispatchQueue.main.async {
                    guard let self else { return }
                    guard self.activeAuthContext === context else { return }
                    self.isAuthInProgress = false
                    self.activeAuthContext = nil
                    if success {
                        self.didCompleteAutoAuthAttempt = true
                        self.isAuthenticated = true
                        self.handlePostUnlock()
                        return
                    }

                    let laCode = (error as? LAError)?.code
                    // In iOS remote app extensions, evaluatePolicy can transiently fail right as the
                    // sheet finishes presenting. Retry automatically before exposing the fallback button.
                    if (laCode == .notInteractive || laCode == .systemCancel || laCode == .appCancel),
                       self.autoAuthRetryCount < 4,
                       self.view.window != nil
                    {
                        self.autoAuthRetryCount += 1
                        let backoff = 0.25 + Double(self.autoAuthRetryCount) * 0.15
                        self.scheduleAutomaticBiometricUnlock(delay: backoff)
                        return
                    }

                    self.didCompleteAutoAuthAttempt = true
                    self.showManualPasscodeFallback(errorCode: laCode)
                }
            }
            return
        }

        // Biometrics unavailable, not enrolled, or locked out: expose the blue passcode button directly.
        isAuthInProgress = false
        activeAuthContext = nil
        didCompleteAutoAuthAttempt = true
        showManualPasscodeFallback(errorCode: (bioError as? LAError)?.code)
    }

    private func showManualPasscodeFallback(errorCode: LAError.Code?) {
        lockIconView.image = UIImage(systemName: "lock.fill")
        configureUnlockButton()
        lockUnlockButton.isHidden = false
        switch errorCode {
        case .biometryLockout:
            lockStatusLabel.text = "Face ID nécessite le code de l'iPhone. Appuyez sur le bouton pour déverrouiller."
        case .biometryNotAvailable:
            lockStatusLabel.text = "Face ID indisponible. Appuyez sur le bouton pour déverrouiller avec le code."
        case .biometryNotEnrolled:
            lockStatusLabel.text = "Face ID n'est pas configuré. Appuyez sur le bouton pour déverrouiller avec le code."
        case .userCancel:
            lockStatusLabel.text = "Face ID annulé. Appuyez sur le bouton pour déverrouiller avec le code."
        default:
            lockStatusLabel.text = "Face ID n'a pas reconnu votre visage. Appuyez sur le bouton pour déverrouiller avec le code."
        }
        updateLockOverlay()
    }

    private func triggerDevicePasscodeOrFallbackUnlock() {
        guard !isAuthInProgress else { return }
        if isAuthenticated {
            handlePostUnlock()
            return
        }
        isAuthInProgress = true
        let reason = biometricReasonForCurrentRequest()
        let context = LAContext()
        activeAuthContext = context

        var authError: NSError?
        guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &authError) else {
            isAuthInProgress = false
            activeAuthContext = nil
            lockStatusLabel.text = "Activez Face ID ou un code sur cet iPhone pour déverrouiller LocalVault."
            return
        }
        context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { [weak self] success, error in
            DispatchQueue.main.async {
                guard let self else { return }
                guard self.activeAuthContext === context else { return }
                self.isAuthInProgress = false
                self.activeAuthContext = nil
                if success {
                    self.isAuthenticated = true
                    self.handlePostUnlock()
                } else {
                    self.showManualPasscodeFallback(errorCode: (error as? LAError)?.code)
                }
            }
        }
    }

    private func biometricReasonForCurrentRequest() -> String {
        if isPasskeyPicker, allPasskeys.count == 1, let key = allPasskeys.first {
            return String(format: passkeyText.reason, key.userName, key.rpId)
        }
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
        } else if #available(iOS 17.0, *), isAuthenticated, isPasskeyPicker,
                  let params = activePasskeyParams as? ASPasskeyCredentialRequestParameters,
                  allPasskeys.count == 1, let key = allPasskeys.first {
            // The system selected LocalVault and the user just authorized this request.
            deliverPasskeyAssertion(passkey: key, clientDataHash: params.clientDataHash)
        }
    }

    private func completePendingCredentialRequest() {
        guard let credentialRequest = pendingCredentialRequest else { return }
        pendingCredentialRequest = nil
        if #available(iOS 17.0, *), let pkRequest = credentialRequest as? ASPasskeyCredentialRequest {
            let passkeys = AutofillSharedStore.loadPasskeys()
            guard let matched = matchPasskey(identity: pkRequest.credentialIdentity, in: passkeys) else {
                showMissingPasskey()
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
        guard AutofillSharedStore.appendPendingPasskey(created.passkey) else {
            cancelRequest(.failed)
            return
        }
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
        guard isAuthenticated, !assertionSubmitted else { return }
        guard let signed = PasskeyCrypto.signAssertion(passkey: passkey, clientDataHash: clientDataHash) else {
            showMissingPasskey()
            return
        }
        assertionSubmitted = true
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
        // A password entry or another key with the same email is not interchangeable.
        guard let requested = identity as? ASPasskeyCredentialIdentity,
              !requested.credentialID.isEmpty else { return nil }
        return list.first {
            $0.rpId.lowercased() == requested.relyingPartyIdentifier.lowercased()
                && PasskeyCrypto.decodeBase64Flexible($0.credentialId) == requested.credentialID
                && (requested.userHandle.isEmpty || PasskeyCrypto.decodeBase64Flexible($0.userHandleB64) == requested.userHandle)
        }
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
        if isViewLoaded {
            view.endEditing(true)
        }
        AutofillSharedStore.recordUsage(entryId: entry.id)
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
        case .textInsert:
            if #available(iOS 18.0, *) {
                let text: String
                if let uri = entry.totpSecret, let code = TotpCode.current(uri: uri) {
                    text = code
                } else if !entry.password.isEmpty {
                    text = entry.password
                } else {
                    text = entry.username
                }
                extensionContext.completeRequest(withTextToInsert: text, completionHandler: nil)
            } else {
                cancelRequest(.failed)
            }
        case .password:
            let credential = ASPasswordCredential(user: entry.username, password: entry.password)
            let context = extensionContext
            AutofillSharedStore.promoteActiveOtp(for: entry) {
                context.completeRequest(
                    withSelectedCredential: credential,
                    completionHandler: nil
                )
            }
        }
    }

    private func deduplicateById(_ entries: [AutofillEntry]) -> [AutofillEntry] {
        var seen = Set<String>()
        return entries.filter { seen.insert($0.id).inserted }
    }

    private func filter(
        entries: [AutofillEntry],
        serviceIdentifiers: [ASCredentialServiceIdentifier]
    ) -> [AutofillEntry] {
        guard !serviceIdentifiers.isEmpty else { return [] }
        let matched = entries
            .filter { entry in
                serviceIdentifiers.contains { ident in
                    domainMatches(serviceIdentifier: ident, entryDomain: entry.domain)
                }
            }
            .sorted { AutofillSearch.compareSuggestions($0, $1, usage: usageStats) }
        return deduplicateById(matched)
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
        let host = normalizeServiceHost(serviceIdentifier)
        return AutofillDomainMatcher.domainsMatch(host, entryDomain)
    }

    private func normalizeServiceHost(_ identifier: ASCredentialServiceIdentifier) -> String {
        let raw = identifier.identifier.trimmingCharacters(in: .whitespacesAndNewlines)
        if identifier.type == .URL, let url = URL(string: raw), let host = url.host {
            return AutofillDomainMatcher.normalizeHost(host)
        }
        if let url = URL(string: raw), let host = url.host {
            return AutofillDomainMatcher.normalizeHost(host)
        }
        return AutofillDomainMatcher.normalizeHost(raw)
    }

    private func applySearchFilter() {
        let q = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        if isPasskeyPicker {
            if q.isEmpty {
                filteredPasskeys = allPasskeys
            } else {
                let normQ = AutofillSearch.normalize(q)
                filteredPasskeys = allPasskeys.filter { pk in
                    AutofillSearch.normalize(pk.title).contains(normQ)
                        || AutofillSearch.normalize(pk.userName).contains(normQ)
                        || AutofillSearch.normalize(pk.rpId).contains(normQ)
                }
            }
            if isViewLoaded {
                tableView.reloadData()
                updateEmptyState()
            }
            return
        }
        filteredEntries = deduplicateById(
            AutofillSearch.rank(allEntries, query: q, usage: usageStats)
        )
        if isViewLoaded {
            tableView.reloadData()
            updateEmptyState()
        }
    }

    private var passkeyText: (reason: String, missing: String) {
        switch Locale.preferredLanguages.first?.prefix(2) {
        case "fr": return ("Utiliser la clé de %@ sur %@", "Aucune clé compatible sur cet iPhone. Synchronisez le coffre contenant la clé, puis réessayez.")
        case "es": return ("Usar la llave de %@ en %@", "No hay una llave compatible en este iPhone. Sincroniza la bóveda que contiene la llave y vuelve a intentarlo.")
        case "it": return ("Usa la passkey di %@ su %@", "Nessuna passkey compatibile su questo iPhone. Sincronizza la cassaforte che contiene la passkey e riprova.")
        case "de": return ("Passkey von %@ für %@ verwenden", "Kein passender Passkey auf diesem iPhone. Synchronisiere den Tresor mit dem Passkey und versuche es erneut.")
        case "pt": return ("Usar a chave de %@ em %@", "Não há uma chave compatível neste iPhone. Sincronize o cofre que contém a chave e tente novamente.")
        default: return ("Use the passkey for %@ on %@", "No matching passkey on this iPhone. Sync the vault containing the passkey and try again.")
        }
    }

    private func showMissingPasskey() {
        isPasskeyPicker = true
        allPasskeys = []
        filteredPasskeys = []
        activePasskeyParams = nil
        tableView.reloadData()
        updateLockOverlay()
    }

    private func updateEmptyState() {
        guard isViewLoaded else { return }
        if isPasskeyPicker {
            emptyLabel.text = allPasskeys.isEmpty ? passkeyText.missing : "Aucune clé d'accès LocalVault pour ce site."
            searchBar.isHidden = !isAuthenticated || allPasskeys.isEmpty
            emptyLabel.isHidden = !isAuthenticated || !filteredPasskeys.isEmpty
        } else if isOneTimeCodeOnly {
            emptyLabel.text = allEntries.isEmpty
                ? "Aucun code 2FA (TOTP) configuré dans LocalVault."
                : "Aucun code 2FA trouvé pour cette recherche."
            let hasRows = !filteredEntries.isEmpty || (searchQuery.isEmpty && !suggestedEntries.isEmpty)
            emptyLabel.isHidden = !isAuthenticated || hasRows
        } else {
            emptyLabel.text = allEntries.isEmpty
                ? "Ouvrez LocalVault une fois pour préparer le remplissage automatique."
                : "Aucun identifiant trouvé."
            let hasRows = !filteredEntries.isEmpty || (searchQuery.isEmpty && !suggestedEntries.isEmpty)
            emptyLabel.isHidden = !isAuthenticated || hasRows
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
        if isTextInsertMode {
            if searchQuery.isEmpty && !suggestedEntries.isEmpty {
                return section == 0 ? "Codes 2FA actifs" : "Tous les identifiants"
            }
            return filteredEntries.isEmpty ? nil : "Identifiants LocalVault"
        }
        if isOneTimeCodeOnly {
            if searchQuery.isEmpty && !suggestedEntries.isEmpty {
                return section == 0 ? "Code 2FA pour ce site" : "Tous les codes 2FA"
            }
            return filteredEntries.isEmpty ? nil : "Codes 2FA LocalVault"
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
        guard let cell = tableView.dequeueReusableCell(
            withIdentifier: AutofillCredentialCell.reuseId,
            for: indexPath
        ) as? AutofillCredentialCell else {
            return UITableViewCell()
        }

        if isPasskeyPicker {
            let pk = filteredPasskeys[indexPath.row]
            let badge = AutofillBrandCatalog.badgeImage(title: pk.title, domain: pk.rpId, size: 38)
            cell.configure(
                badge: badge,
                primaryText: pk.userName.isEmpty ? pk.title : pk.userName,
                secondaryText: pk.rpId,
                isFavorite: false,
                badgeLabel: "Clé"
            )
            return cell
        }

        let entry = entryFor(indexPath)
        let isSuggestionSection = searchQuery.isEmpty && !suggestedEntries.isEmpty && indexPath.section == 0
        let brand = AutofillBrandCatalog.detectBrand(title: entry.title, domain: entry.domain)
        let badge = AutofillBrandCatalog.badgeImage(title: entry.title, domain: entry.domain, size: 38)

        let primaryText: String
        let secondaryText: String
        if isSuggestionSection && !entry.username.isEmpty {
            primaryText = entry.username
            secondaryText = brand?.name ?? (entry.domain.isEmpty ? entry.title : entry.domain)
        } else {
            primaryText = entry.title
            secondaryText = entry.username.isEmpty ? entry.domain : entry.username
        }

        let pill: String?
        if isOneTimeCodeOnly || isTextInsertMode {
            pill = formattedTotpCode(for: entry) ?? (hasValidTotp(entry) ? "2FA" : nil)
        } else {
            pill = hasValidTotp(entry) ? "2FA" : nil
        }
        cell.configure(
            badge: badge,
            primaryText: primaryText,
            secondaryText: secondaryText,
            isFavorite: entry.isFavorite,
            badgeLabel: pill
        )
        return cell
    }

    func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
        tableView.deselectRow(at: indexPath, animated: true)
        if isPasskeyPicker {
            guard isAuthenticated, !assertionSubmitted, filteredPasskeys.indices.contains(indexPath.row) else { return }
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
        let kind: DeliveryKind
        if isOneTimeCodeOnly {
            kind = .oneTimeCode
        } else if isTextInsertMode {
            kind = .textInsert
        } else {
            kind = .password
        }
        authenticateAndDeliver(entry: entry, kind: kind)
    }

    private func entryFor(_ indexPath: IndexPath) -> AutofillEntry {
        if searchQuery.isEmpty && !suggestedEntries.isEmpty && indexPath.section == 0 {
            return suggestedEntries[indexPath.row]
        }
        return filteredEntries[indexPath.row]
    }
}

// MARK: - Branded Credential Cell

private final class AutofillCredentialCell: UITableViewCell {
    static let reuseId = "AutofillCredentialCell"

    private let badgeContainer = UIView()
    private let badgeImageView = UIImageView()
    private let favBadge = UIImageView(image: UIImage(systemName: "star.fill"))
    private let primaryLabel = UILabel()
    private let secondaryLabel = UILabel()
    private let pillLabel = UILabel()

    override init(style: UITableViewCell.CellStyle, reuseIdentifier: String?) {
        super.init(style: style, reuseIdentifier: reuseIdentifier)
        accessoryType = .disclosureIndicator
        setupLayout()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) {
        fatalError("init(coder:) has not been implemented")
    }

    private func setupLayout() {
        badgeContainer.translatesAutoresizingMaskIntoConstraints = false

        badgeImageView.translatesAutoresizingMaskIntoConstraints = false
        badgeImageView.contentMode = .scaleAspectFit
        badgeImageView.layer.cornerRadius = 10
        badgeImageView.clipsToBounds = true
        badgeContainer.addSubview(badgeImageView)

        favBadge.translatesAutoresizingMaskIntoConstraints = false
        favBadge.tintColor = .white
        favBadge.backgroundColor = .systemAmberCompat
        favBadge.contentMode = .center
        favBadge.preferredSymbolConfiguration = UIImage.SymbolConfiguration(pointSize: 8.5, weight: .bold)
        favBadge.layer.cornerRadius = 7.5
        favBadge.clipsToBounds = true
        favBadge.isHidden = true
        badgeContainer.addSubview(favBadge)

        primaryLabel.translatesAutoresizingMaskIntoConstraints = false
        primaryLabel.font = .systemFont(ofSize: 15.5, weight: .semibold)
        primaryLabel.textColor = .label
        primaryLabel.lineBreakMode = .byTruncatingTail

        secondaryLabel.translatesAutoresizingMaskIntoConstraints = false
        secondaryLabel.font = .systemFont(ofSize: 13, weight: .regular)
        secondaryLabel.textColor = .secondaryLabel
        secondaryLabel.lineBreakMode = .byTruncatingTail

        let textStack = UIStackView(arrangedSubviews: [primaryLabel, secondaryLabel])
        textStack.translatesAutoresizingMaskIntoConstraints = false
        textStack.axis = .vertical
        textStack.spacing = 2

        pillLabel.translatesAutoresizingMaskIntoConstraints = false
        pillLabel.font = .systemFont(ofSize: 10.5, weight: .bold)
        pillLabel.textColor = .systemBlue
        pillLabel.backgroundColor = UIColor.systemBlue.withAlphaComponent(0.12)
        pillLabel.textAlignment = .center
        pillLabel.layer.cornerRadius = 6
        pillLabel.clipsToBounds = true
        pillLabel.isHidden = true
        pillLabel.setContentHuggingPriority(.required, for: .horizontal)
        pillLabel.setContentCompressionResistancePriority(.required, for: .horizontal)

        contentView.addSubview(badgeContainer)
        contentView.addSubview(textStack)
        contentView.addSubview(pillLabel)

        NSLayoutConstraint.activate([
            badgeContainer.leadingAnchor.constraint(equalTo: contentView.leadingAnchor, constant: 14),
            badgeContainer.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            badgeContainer.widthAnchor.constraint(equalToConstant: 38),
            badgeContainer.heightAnchor.constraint(equalToConstant: 38),

            badgeImageView.topAnchor.constraint(equalTo: badgeContainer.topAnchor),
            badgeImageView.leadingAnchor.constraint(equalTo: badgeContainer.leadingAnchor),
            badgeImageView.trailingAnchor.constraint(equalTo: badgeContainer.trailingAnchor),
            badgeImageView.bottomAnchor.constraint(equalTo: badgeContainer.bottomAnchor),

            favBadge.widthAnchor.constraint(equalToConstant: 15),
            favBadge.heightAnchor.constraint(equalToConstant: 15),
            favBadge.trailingAnchor.constraint(equalTo: badgeContainer.trailingAnchor, constant: 3),
            favBadge.bottomAnchor.constraint(equalTo: badgeContainer.bottomAnchor, constant: 3),

            textStack.leadingAnchor.constraint(equalTo: badgeContainer.trailingAnchor, constant: 12),
            textStack.topAnchor.constraint(equalTo: contentView.topAnchor, constant: 10),
            textStack.bottomAnchor.constraint(equalTo: contentView.bottomAnchor, constant: -10),
            textStack.trailingAnchor.constraint(lessThanOrEqualTo: pillLabel.leadingAnchor, constant: -8),

            pillLabel.trailingAnchor.constraint(equalTo: contentView.trailingAnchor, constant: -8),
            pillLabel.centerYAnchor.constraint(equalTo: contentView.centerYAnchor),
            pillLabel.widthAnchor.constraint(greaterThanOrEqualToConstant: 34),
            pillLabel.heightAnchor.constraint(equalToConstant: 20),
        ])
    }

    func configure(
        badge: UIImage,
        primaryText: String,
        secondaryText: String,
        isFavorite: Bool,
        badgeLabel: String?
    ) {
        badgeImageView.image = badge
        primaryLabel.text = primaryText
        secondaryLabel.text = secondaryText
        secondaryLabel.isHidden = secondaryText.isEmpty
        favBadge.isHidden = !isFavorite
        if let badgeLabel, !badgeLabel.isEmpty {
            pillLabel.text = "  \(badgeLabel)  "
            pillLabel.isHidden = false
        } else {
            pillLabel.text = nil
            pillLabel.isHidden = true
        }
    }
}

private extension UIColor {
    static let systemAmberCompat = UIColor(red: 0.96, green: 0.65, blue: 0.08, alpha: 1.0)
}

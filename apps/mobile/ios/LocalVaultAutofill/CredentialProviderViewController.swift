import AuthenticationServices
import LocalAuthentication
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController,
    UITableViewDataSource, UITableViewDelegate, UISearchBarDelegate
{
    private var allEntries: [AutofillEntry] = []
    private var suggestedEntries: [AutofillEntry] = []
    private var filteredEntries: [AutofillEntry] = []
    private var isOneTimeCodeOnly = false
    private var searchQuery = ""
    private var isAuthenticated = false

    private let searchBar = UISearchBar()
    private let tableView = UITableView(frame: .zero, style: .insetGrouped)
    private let emptyLabel = UILabel()

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        setupUI()
        allEntries = AutofillSharedStore.load()
        filteredEntries = allEntries
        tableView.reloadData()
        updateEmptyState()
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

        view.addSubview(navBar)
        view.addSubview(searchBar)
        view.addSubview(tableView)
        view.addSubview(emptyLabel)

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
        ])
    }

    @objc private func cancelTapped() {
        cancelRequest(.userCanceled)
    }

    private enum DeliveryKind {
        case password
        case oneTimeCode
    }

    override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        isOneTimeCodeOnly = false
        allEntries = AutofillSharedStore.load()
        suggestedEntries = filter(entries: allEntries, serviceIdentifiers: serviceIdentifiers)
        applySearchFilter()
    }

    @available(iOS 18.0, *)
    override func prepareOneTimeCodeCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
        isOneTimeCodeOnly = true
        allEntries = AutofillSharedStore.load().filter { $0.totpSecret != nil }
        suggestedEntries = filter(entries: allEntries, serviceIdentifiers: serviceIdentifiers)
        applySearchFilter()
    }

    override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
        // Require interactive biometric check so secrets are never filled without Face ID / passcode.
        cancelRequest(.userInteractionRequired)
    }

    override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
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
        authenticateAndDeliver(entry: entry, kind: kind)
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
        emptyLabel.isHidden = !allEntries.isEmpty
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
        searchQuery.isEmpty && !suggestedEntries.isEmpty ? 2 : 1
    }

    func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
        if searchQuery.isEmpty && !suggestedEntries.isEmpty {
            return section == 0 ? "Suggestions pour ce site" : "Tous les identifiants"
        }
        return filteredEntries.isEmpty ? nil : "Identifiants LocalVault"
    }

    func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
        if searchQuery.isEmpty && !suggestedEntries.isEmpty && section == 0 {
            return suggestedEntries.count
        }
        return filteredEntries.count
    }

    func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
        let cell = tableView.dequeueReusableCell(withIdentifier: "cell", for: indexPath)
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

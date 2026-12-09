import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/item_detail_screen.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:qr_flutter/qr_flutter.dart';

class HomeScreen extends StatefulWidget {
  final VoidCallback onLocked;

  const HomeScreen({super.key, required this.onLocked});

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> with WidgetsBindingObserver {
  int _tabIndex = 0;
  String _section = 'all';
  String? _selectedVaultId;
  String _query = '';
  bool _loading = true;

  List<MobileVault> _vaults = const [];
  List<MobileItemSummary> _items = const [];
  List<MobilePeer> _peers = const [];
  String _pairingPayload = '';
  bool _hasRecovery = false;

  int _genLength = 20;
  bool _genDigits = true;
  bool _genSymbols = true;
  String _generatedPassword = '';

  final _searchCtrl = TextEditingController();
  final _pairInputCtrl = TextEditingController();
  DateTime? _pausedAt;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _refreshAll();
    _regeneratePassword();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _searchCtrl.dispose();
    _pairInputCtrl.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused) {
      _pausedAt = DateTime.now();
    } else if (state == AppLifecycleState.resumed && _pausedAt != null) {
      final elapsed = DateTime.now().difference(_pausedAt!);
      _pausedAt = null;
      if (elapsed.inSeconds >= 120) {
        _lockNow();
      }
    }
  }

  Future<void> _refreshAll() async {
    setState(() => _loading = true);
    try {
      final vaults = await listVaults();
      final status = await currentStatus();
      final items = _query.trim().isNotEmpty
          ? await searchItems(query: _query.trim())
          : await listItems(vaultId: _selectedVaultId, section: _section);
      final peers = await listPeers();
      if (!mounted) return;
      setState(() {
        _vaults = vaults;
        _items = items;
        _peers = peers;
        _hasRecovery = status.hasRecoveryCode;
        _loading = false;
      });
    } catch (err) {
      if (mounted) {
        setState(() => _loading = false);
        _snack('Erreur de chargement : $err');
      }
    }
  }

  Future<void> _reloadItems() async {
    try {
      final items = _query.trim().isNotEmpty
          ? await searchItems(query: _query.trim())
          : await listItems(vaultId: _selectedVaultId, section: _section);
      if (!mounted) return;
      setState(() => _items = items);
    } catch (err) {
      _snack('Impossible de charger les éléments : $err');
    }
  }

  Future<void> _regeneratePassword() async {
    try {
      final pw = await generatePassword(
        length: BigInt.from(_genLength),
        digits: _genDigits,
        symbols: _genSymbols,
      );
      if (mounted) setState(() => _generatedPassword = pw);
    } catch (err) {
      _snack('Générateur indisponible : $err');
    }
  }

  Future<void> _lockNow() async {
    await lockVault();
    if (mounted) widget.onLocked();
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), behavior: SnackBarBehavior.floating),
    );
  }

  Future<void> _openCreateItem() async {
    if (_vaults.isEmpty) return;
    final defaultVault = _selectedVaultId ??
        _vaults.firstWhere((v) => v.kind == 'personal', orElse: () => _vaults.first).id;
    final created = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemEditorScreen(vaults: _vaults, initialVaultId: defaultVault),
      ),
    );
    if (created == true) {
      await _refreshAll();
    }
  }

  Future<void> _promptNewVault() async {
    final ctrl = TextEditingController();
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Nouveau coffre'),
        content: TextField(
          controller: ctrl,
          autofocus: true,
          decoration: const InputDecoration(hintText: 'Ex. Travail, Famille…'),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx), child: const Text('Annuler')),
          FilledButton(onPressed: () => Navigator.pop(ctx, ctrl.text.trim()), child: const Text('Créer')),
        ],
      ),
    );
    ctrl.dispose();
    if (name == null || name.isEmpty) return;
    try {
      await createVault(name: name);
      _snack('Coffre « $name » créé.');
      await _refreshAll();
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _pickAndImport1Pux() async {
    final files = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['1pux'],
    );
    final path = files.isNotEmpty ? files.first.path : null;
    if (path == null || path.isEmpty) return;
    try {
      final prev = await preview1Pux(path: path);
      if (!mounted) return;
      final confirm = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Importer depuis 1Password (.1pux)'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('${prev.totalItems} élément(s) détecté(s) dans ${prev.vaults.length} coffre(s).'),
              if (prev.totalArchived > BigInt.zero)
                Text('${prev.totalArchived} élément(s) archivé(s).'),
              if (prev.attachmentsSkipped.isNotEmpty)
                Padding(
                  padding: const EdgeInsets.only(top: 8),
                  child: Text(
                    'Remarque : ${prev.attachmentsSkipped.length} pièce(s) jointe(s) ne seront pas importées.',
                    style: const TextStyle(fontSize: 12, color: Colors.orange),
                  ),
                ),
            ],
          ),
          actions: [
            TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Annuler')),
            FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Importer')),
          ],
        ),
      );
      if (confirm != true) return;
      final report = await import1Pux(path: path, preserveVaults: true);
      _snack('${report.imported} élément(s) importé(s) depuis 1Password.');
      await _refreshAll();
    } catch (err) {
      _snack('Erreur d\'import : $err');
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(
          switch (_tabIndex) {
            0 => 'Éléments',
            1 => 'Coffres',
            2 => 'Générateur',
            _ => 'Synchro & Sécurité',
          },
          style: const TextStyle(fontWeight: FontWeight.w700),
        ),
        actions: [
          IconButton(
            icon: const Icon(Icons.lock_outline_rounded),
            tooltip: 'Verrouiller',
            onPressed: _lockNow,
          ),
        ],
      ),
      floatingActionButton: _tabIndex == 0
          ? FloatingActionButton(
              onPressed: _openCreateItem,
              child: const Icon(Icons.add_rounded),
            )
          : null,
      bottomNavigationBar: NavigationBar(
        selectedIndex: _tabIndex,
        onDestinationSelected: (idx) => setState(() => _tabIndex = idx),
        destinations: const [
          NavigationDestination(icon: Icon(Icons.key_outlined), selectedIcon: Icon(Icons.key_rounded), label: 'Éléments'),
          NavigationDestination(icon: Icon(Icons.folder_outlined), selectedIcon: Icon(Icons.folder_rounded), label: 'Coffres'),
          NavigationDestination(icon: Icon(Icons.password_outlined), selectedIcon: Icon(Icons.password_rounded), label: 'Générateur'),
          NavigationDestination(icon: Icon(Icons.sync_rounded), label: 'Synchro'),
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : IndexedStack(
              index: _tabIndex,
              children: [
                _buildItemsTab(),
                _buildVaultsTab(),
                _buildGeneratorTab(),
                _buildSyncSecurityTab(),
              ],
            ),
    );
  }

  Widget _buildItemsTab() {
    final filters = [
      ('all', 'Tous'),
      ('favorites', 'Favoris'),
      ('archived', 'Archivé'),
      ('trash', 'Corbeille'),
    ];
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
          child: TextField(
            controller: _searchCtrl,
            decoration: InputDecoration(
              hintText: 'Rechercher un mot de passe, site, tag…',
              prefixIcon: const Icon(Icons.search_rounded),
              suffixIcon: _query.isNotEmpty
                  ? IconButton(
                      icon: const Icon(Icons.close_rounded),
                      onPressed: () {
                        _searchCtrl.clear();
                        setState(() => _query = '');
                        _reloadItems();
                      },
                    )
                  : null,
            ),
            onChanged: (val) {
              setState(() => _query = val);
              _reloadItems();
            },
          ),
        ),
        SizedBox(
          height: 40,
          child: ListView.separated(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            scrollDirection: Axis.horizontal,
            itemCount: filters.length + (_selectedVaultId != null ? 1 : 0),
            separatorBuilder: (_, _) => const SizedBox(width: 8),
            itemBuilder: (_, idx) {
              if (_selectedVaultId != null && idx == 0) {
                final vName = _vaults
                    .firstWhere((v) => v.id == _selectedVaultId, orElse: () => _vaults.first)
                    .name;
                return InputChip(
                  label: Text('Coffre : $vName'),
                  selected: true,
                  onDeleted: () {
                    setState(() {
                      _selectedVaultId = null;
                      _section = 'all';
                    });
                    _reloadItems();
                  },
                );
              }
              final filter = filters[_selectedVaultId != null ? idx - 1 : idx];
              final selected = _selectedVaultId == null && _section == filter.$1;
              return ChoiceChip(
                label: Text(filter.$2),
                selected: selected,
                onSelected: (_) {
                  setState(() {
                    _selectedVaultId = null;
                    _section = filter.$1;
                  });
                  _reloadItems();
                },
              );
            },
          ),
        ),
        const SizedBox(height: 8),
        Expanded(
          child: RefreshIndicator(
            onRefresh: _refreshAll,
            child: _items.isEmpty
                ? ListView(
                    children: const [
                      SizedBox(height: 100),
                      Center(child: Text('Aucun élément ici.')),
                    ],
                  )
                : ListView.separated(
                    padding: const EdgeInsets.fromLTRB(16, 4, 16, 90),
                    itemCount: _items.length,
                    separatorBuilder: (_, _) => const SizedBox(height: 8),
                    itemBuilder: (_, idx) {
                      final item = _items[idx];
                      final meta = categoryMetaOf(item.kind);
                      return Card(
                        child: ListTile(
                          shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
                          leading: Container(
                            width: 40,
                            height: 40,
                            decoration: BoxDecoration(
                              color: meta.color.withValues(alpha: 0.14),
                              borderRadius: BorderRadius.circular(11),
                            ),
                            child: Icon(meta.icon, color: meta.color, size: 22),
                          ),
                          title: Text(item.title, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontWeight: FontWeight.w600)),
                          subtitle: Text(
                            item.username.isNotEmpty ? item.username : meta.label,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          trailing: Row(
                            mainAxisSize: MainAxisSize.min,
                            children: [
                              if (item.hasTotp)
                                const Padding(
                                  padding: EdgeInsets.only(right: 6),
                                  child: Icon(Icons.timer_outlined, size: 17),
                                ),
                              if (item.favorite)
                                const Icon(Icons.star_rounded, size: 18, color: Colors.amber),
                            ],
                          ),
                          onTap: () async {
                            final changed = await Navigator.of(context).push<bool>(
                              MaterialPageRoute(
                                builder: (_) => ItemDetailScreen(itemId: item.id, vaults: _vaults),
                              ),
                            );
                            if (changed == true) await _refreshAll();
                          },
                        ),
                      );
                    },
                  ),
          ),
        ),
      ],
    );
  }

  Widget _buildVaultsTab() {
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        for (final vault in _vaults) ...[
          Card(
            child: ListTile(
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
              leading: Icon(
                vault.kind == 'personal' ? Icons.person_outline_rounded : Icons.folder_shared_outlined,
                color: Theme.of(context).colorScheme.primary,
              ),
              title: Text(vault.name, style: const TextStyle(fontWeight: FontWeight.w600)),
              subtitle: Text('${vault.itemCount} élément(s)'),
              trailing: const Icon(Icons.chevron_right_rounded),
              onTap: () {
                setState(() {
                  _selectedVaultId = vault.id;
                  _section = 'vault';
                  _tabIndex = 0;
                });
                _reloadItems();
              },
            ),
          ),
          const SizedBox(height: 10),
        ],
        FilledButton.tonalIcon(
          onPressed: _promptNewVault,
          icon: const Icon(Icons.create_new_folder_outlined),
          label: const Text('Créer un nouveau coffre'),
        ),
        const SizedBox(height: 16),
        Card(
          child: ListTile(
            leading: const Icon(Icons.file_download_outlined),
            title: const Text('Importer depuis 1Password (.1pux)', style: TextStyle(fontWeight: FontWeight.w600)),
            subtitle: const Text('Importe tous vos coffres, catégories, tags et codes 2FA en local.'),
            trailing: const Icon(Icons.chevron_right_rounded),
            onTap: _pickAndImport1Pux,
          ),
        ),
      ],
    );
  }

  Widget _buildGeneratorTab() {
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        Card(
          child: Padding(
            padding: const EdgeInsets.all(18),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                SelectableText(
                  _generatedPassword,
                  style: const TextStyle(fontSize: 20, fontWeight: FontWeight.w700, fontFamily: 'monospace'),
                ),
                const SizedBox(height: 18),
                Row(
                  children: [
                    Text('Longueur : $_genLength'),
                    Expanded(
                      child: Slider(
                        min: 12,
                        max: 48,
                        divisions: 36,
                        value: _genLength.toDouble(),
                        onChanged: (val) {
                          setState(() => _genLength = val.round());
                          _regeneratePassword();
                        },
                      ),
                    ),
                  ],
                ),
                SwitchListTile.adaptive(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Chiffres (0-9)'),
                  value: _genDigits,
                  onChanged: (val) {
                    setState(() => _genDigits = val);
                    _regeneratePassword();
                  },
                ),
                SwitchListTile.adaptive(
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Symboles (!@#…)'),
                  value: _genSymbols,
                  onChanged: (val) {
                    setState(() => _genSymbols = val);
                    _regeneratePassword();
                  },
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    Expanded(
                      child: FilledButton.icon(
                        onPressed: () async {
                          await Clipboard.setData(ClipboardData(text: _generatedPassword));
                          _snack('Mot de passe copié');
                        },
                        icon: const Icon(Icons.copy_rounded),
                        label: const Text('Copier'),
                      ),
                    ),
                    const SizedBox(width: 10),
                    OutlinedButton.icon(
                      onPressed: _regeneratePassword,
                      icon: const Icon(Icons.refresh_rounded),
                      label: const Text('Nouveau'),
                    ),
                  ],
                ),
              ],
            ),
          ),
        ),
      ],
    );
  }

  Widget _buildSyncSecurityTab() {
    return ListView(
      padding: const EdgeInsets.all(16),
      children: [
        Card(
          child: Padding(
            padding: const EdgeInsets.all(16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                const Text('Synchronisation Wi-Fi P2P (Rust / iroh)', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15)),
                const SizedBox(height: 6),
                Text(
                  'Appairez votre téléphone et votre Mac sur le même Wi-Fi, sans serveur tiers.',
                  style: TextStyle(fontSize: 12.5, color: Theme.of(context).colorScheme.onSurfaceVariant),
                ),
                const SizedBox(height: 12),
                OutlinedButton.icon(
                  onPressed: () async {
                    try {
                      final pairing = await getPairingPayload();
                      if (mounted) setState(() => _pairingPayload = pairing);
                    } catch (err) {
                      _snack(err.toString());
                    }
                  },
                  icon: const Icon(Icons.qr_code_2_rounded),
                  label: Text(
                    _pairingPayload.isEmpty
                        ? 'Afficher mon QR code de connexion'
                        : 'Générer un nouveau QR code',
                  ),
                ),
                if (_pairingPayload.isNotEmpty) ...[
                  const SizedBox(height: 14),
                  Center(
                    child: Container(
                      padding: const EdgeInsets.all(10),
                      decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(12)),
                      child: QrImageView(data: _pairingPayload, version: QrVersions.auto, size: 170),
                    ),
                  ),
                  const SizedBox(height: 8),
                  TextButton.icon(
                    onPressed: () async {
                      await Clipboard.setData(ClipboardData(text: _pairingPayload));
                      _snack('Code de connexion copié');
                    },
                    icon: const Icon(Icons.copy_rounded, size: 16),
                    label: const Text('Copier mon code de connexion'),
                  ),
                ],
                const SizedBox(height: 10),
                OutlinedButton.icon(
                  onPressed: () async {
                    final scanned = await Navigator.of(context).push<String>(
                      MaterialPageRoute(
                        builder: (_) => const QrScannerScreen(
                          title: 'Scanner un appareil',
                          subtitle:
                              'Scannez le code QR affiché dans LocalVault sur votre Mac ou autre appareil.',
                        ),
                      ),
                    );
                    if (scanned == null || scanned.trim().isEmpty) return;
                    try {
                      await acceptPairing(payload: scanned.trim());
                      _snack('Appareil connecté et synchronisé.');
                      await _refreshAll();
                    } catch (err) {
                      _snack(err.toString());
                    }
                  },
                  icon: const Icon(Icons.qr_code_scanner_rounded),
                  label: const Text('Scanner le QR code d\'un autre appareil'),
                ),
                const SizedBox(height: 10),
                TextField(
                  controller: _pairInputCtrl,
                  decoration: const InputDecoration(
                    labelText: 'Ou coller le code d\'appairage du Mac',
                  ),
                ),
                const SizedBox(height: 10),
                Row(
                  children: [
                    Expanded(
                      child: OutlinedButton(
                        onPressed: () async {
                          final payload = _pairInputCtrl.text.trim();
                          if (payload.isEmpty) return;
                          try {
                            await acceptPairing(payload: payload);
                            _pairInputCtrl.clear();
                            _snack('Appareil appairé.');
                            await _refreshAll();
                          } catch (err) {
                            _snack(err.toString());
                          }
                        },
                        child: const Text('Appairer'),
                      ),
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: FilledButton.icon(
                        onPressed: () async {
                          try {
                            final n = await syncNow();
                            _snack('Synchro terminée ($n appareil(s)).');
                            await _refreshAll();
                          } catch (err) {
                            _snack(err.toString());
                          }
                        },
                        icon: const Icon(Icons.sync_rounded),
                        label: const Text('Synchroniser'),
                      ),
                    ),
                  ],
                ),
                if (_peers.isNotEmpty) ...[
                  const SizedBox(height: 12),
                  Text('Appareils de confiance (${_peers.length})', style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13)),
                  for (final p in _peers)
                    Padding(
                      padding: const EdgeInsets.only(top: 4),
                      child: Text('• ${p.deviceName}', style: const TextStyle(fontSize: 12.5)),
                    ),
                ],
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),
        Card(
          child: Column(
            children: [
              ListTile(
                leading: const Icon(Icons.key_rounded),
                title: Text(_hasRecovery ? 'Renouveler le code de récupération' : 'Créer un code de récupération'),
                subtitle: const Text('Code cryptographique 160 bits pour récupérer le coffre en cas d\'oubli.'),
                onTap: () async {
                  try {
                    final code = await createRecoveryCode();
                    if (!mounted) return;
                    await showDialog<void>(
                      context: context,
                      builder: (ctx) => AlertDialog(
                        title: const Text('Code de récupération'),
                        content: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            const Text('Conservez ce code en lieu sûr. Il ne sera plus réaffiché.'),
                            const SizedBox(height: 12),
                            SelectableText(code, style: const TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w700)),
                          ],
                        ),
                        actions: [
                          TextButton(
                            onPressed: () async {
                              await Clipboard.setData(ClipboardData(text: code));
                              _snack('Code copié');
                            },
                            child: const Text('Copier'),
                          ),
                          FilledButton(onPressed: () => Navigator.pop(ctx), child: const Text('Noté')),
                        ],
                      ),
                    );
                    await _refreshAll();
                  } catch (err) {
                    _snack(err.toString());
                  }
                },
              ),
              const Divider(height: 1),
              ListTile(
                leading: const Icon(Icons.fingerprint_rounded),
                title: const Text('Effacer la clé biométrique locale'),
                subtitle: const Text('Exigera le mot de passe maître au prochain déverrouillage.'),
                onTap: () async {
                  await BiometricStore.clearSecret();
                  _snack('Clé biométrique effacée.');
                },
              ),
            ],
          ),
        ),
      ],
    );
  }
}

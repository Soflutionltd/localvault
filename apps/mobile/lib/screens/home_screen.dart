import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/add_account_sheet.dart';
import 'package:mobile/screens/item_detail_screen.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/screens/onboarding_steps.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/item_search.dart';
import 'package:mobile/widgets/brand_badge.dart';
import 'package:mobile/widgets/watchtower_sheet.dart';
import 'package:qr_flutter/qr_flutter.dart';

class HomeScreen extends StatefulWidget {
  final VoidCallback onLocked;

  const HomeScreen({super.key, required this.onLocked});

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> with WidgetsBindingObserver {
  int _tab = 0; // 0: Accueil, 1: Éléments, 2: Sécurité
  List<MobileAccount> _accounts = [];
  List<MobileVault> _vaults = [];
  List<MobileItemSummary> _allItems = [];
  List<MobileItemSummary> _filteredItems = [];
  final _itemsSearchCtrl = TextEditingController();
  String _itemsSearchQuery = '';
  List<MobilePeer> _peers = [];
  List<MobileGuardianSummary> _guardians = [];
  List<MobileGuardedVaultSummary> _guardedVaults = [];
  List<MobileFolderBackupEntry> _folderBackups = [];
  String? _icloudBackupPath;
  bool _icloudAutoBackup = false;
  bool _icloudBusy = false;
  bool _icloudInitialized = false;
  MobileSecurityAudit? _audit;
  String? _selectedVaultId;
  String _section = 'all';
  String _categoryFilter = 'all';
  bool _loading = true;
  bool _hasRecovery = false;
  bool _autofillEnabled = false;
  bool _autofillSupported = false;
  bool _biometricSupported = false;
  bool _biometricEnabled = false;
  String _biometricLabel = 'Face ID';
  LockPolicy _lockPolicy = LockPolicy.balanced;
  bool _showWebsiteIcons = true;
  bool _hibpEnabled = false;

  bool _showFavorites = true;
  bool _showRecent = true;
  bool _showVaults = true;

  // Password generator state
  int _genLength = 20;
  bool _genDigits = true;
  bool _genSymbols = true;
  String _generatedPassword = '';

  // Pairing state (generated strictly on demand)
  String _pairingPayload = '';
  final _pairInputCtrl = TextEditingController();

  DateTime? _pausedAt;
  Timer? _syncWatchTimer;
  BigInt? _lastSyncRevision;
  bool _syncWatchBusy = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    CredentialExchangeBridge.setHandlers(
      onReady: _drainCredentialExchange,
      onError: (msg) {
        if (mounted) _snack(msg);
      },
    );
    _refreshAll();
    _regenPassword();
    _startSyncWatch();
    unawaited(_autoUnlockSavedSecondaryAccounts());
    unawaited(_drainCredentialExchange());
  }

  @override
  void dispose() {
    CredentialExchangeBridge.clearHandlers();
    _syncWatchTimer?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    _itemsSearchCtrl.dispose();
    _pairInputCtrl.dispose();
    super.dispose();
  }

  MobileAccount? get _activeAccount {
    for (final acc in _accounts) {
      if (acc.active) return acc;
    }
    return _accounts.isNotEmpty ? _accounts.first : null;
  }

  Future<void> _autoUnlockSavedSecondaryAccounts() async {
    try {
      final accounts = await listAccounts();
      final activeBefore = accounts.where((a) => a.active).firstOrNull?.id;
      var unlockedAny = false;
      for (final acc in accounts) {
        if (acc.isPrimary || acc.unlocked) continue;
        final saved = await BiometricStore.readAccountSecret(acc.id);
        if (saved == null || saved.isEmpty) continue;
        try {
          await unlockSecondaryAccount(
            accountId: acc.id,
            password: saved,
            deviceName: BiometricStore.deviceDisplayName(),
          );
          unlockedAny = true;
        } catch (_) {}
      }
      if (unlockedAny) {
        if (activeBefore != null) {
          try {
            await setActiveAccount(accountId: activeBefore);
          } catch (_) {}
        }
        if (mounted) await _refreshAll(silent: true);
      }
    } catch (_) {}
  }

  bool _credentialExchangeBusy = false;

  Future<void> _drainCredentialExchange() async {
    if (!mounted || _credentialExchangeBusy) return;
    _credentialExchangeBusy = true;
    try {
      final err = await CredentialExchangeBridge.consumeLastError();
      if (err != null && err.isNotEmpty && mounted) {
        _snack(err);
      }
      while (true) {
        final payload = await CredentialExchangeBridge.peekPendingPayload();
        if (payload == null || payload.isEmpty) break;
        final report = await importCxfJson(jsonPayload: payload);
        await CredentialExchangeBridge.ackPendingPayload();
        if (!mounted) return;
        await _refreshAll(silent: true);
        unawaited(syncNow().catchError((_) => 0));
        final parts = <String>[
          if (report.passkeysImported > BigInt.zero)
            '${report.passkeysImported} passkey(s) importée(s)',
          if (report.itemsUpdated > BigInt.zero)
            '${report.itemsUpdated} fiche(s) enrichie(s)',
          if (report.itemsCreated > BigInt.zero)
            '${report.itemsCreated} nouvelle(s) fiche(s)',
          if (report.passkeysSkipped > BigInt.zero)
            '${report.passkeysSkipped} déjà présente(s)',
        ];
        _snack(
          parts.isEmpty
              ? 'Transfert depuis ${report.exporter} terminé (aucune nouveauté).'
              : '${report.exporter} : ${parts.join(' · ')}.',
        );
      }
    } catch (err) {
      if (mounted) _snack('Import des passkeys impossible : $err');
    } finally {
      _credentialExchangeBusy = false;
    }
  }

  void _startSyncWatch() {
    _syncWatchTimer?.cancel();
    _syncWatchTimer = Timer.periodic(const Duration(seconds: 1), (_) async {
      if (!mounted || _syncWatchBusy) return;
      _syncWatchBusy = true;
      try {
        final rev = await syncRevision();
        if (_lastSyncRevision != null && rev != _lastSyncRevision) {
          _lastSyncRevision = rev;
          await _refreshAll(silent: true);
        } else {
          _lastSyncRevision ??= rev;
        }
      } catch (_) {
        // Ignore transient bridge errors
      } finally {
        _syncWatchBusy = false;
      }
    });
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.paused) {
      if (_lockPolicy == LockPolicy.strict) {
        // Lock the app immediately while preserving the AutoFill index (which enforces Face ID itself).
        _lockNow();
      } else {
        _pausedAt = DateTime.now();
      }
    } else if (state == AppLifecycleState.resumed && _pausedAt != null) {
      final elapsed = DateTime.now().difference(_pausedAt!);
      _pausedAt = null;
      if (elapsed.inMinutes >= 10) {
        _lockNow();
      } else {
        _refreshAutofillState();
        unawaited(_drainCredentialExchange());
        unawaited(
          syncNow()
              .then((_) => _refreshAll(silent: true))
              .catchError((_) {}),
        );
      }
    }
  }

  Future<String?> _syncIcloudAutoBackupState() async {
    final containerPath = await ICloudBackupBridge.getContainerPath();
    if (containerPath == null) return null;
    if (!_icloudInitialized) {
      _icloudInitialized = true;
      final savedPref = await BiometricStore.readIcloudAutoBackup();
      final shouldEnable = savedPref ?? true;
      if (shouldEnable) {
        final currentFolder = await getSyncFolder();
        if (currentFolder != containerPath) {
          try {
            await setSyncFolder(path: containerPath);
          } catch (_) {
            // Keep running even if iCloud folder sync is temporarily unavailable
          }
        }
        try {
          await setAutoBackupEnabled(enabled: true);
        } catch (_) {}
      }
    }
    return containerPath;
  }

  Future<void> _toggleIcloudAutoBackup(bool enable) async {
    if (_icloudBusy) return;
    setState(() => _icloudBusy = true);
    try {
      await BiometricStore.saveIcloudAutoBackup(enable);
      if (enable) {
        final path = _icloudBackupPath ?? await ICloudBackupBridge.getContainerPath();
        if (path == null) {
          _snack('iCloud Drive indisponible : activez iCloud Drive dans Réglages iOS.');
          return;
        }
        await setSyncFolder(path: path);
        await setAutoBackupEnabled(enabled: true);
        await backupFolderNow();
        _snack('Sauvegarde automatique iCloud Drive activée.');
      } else {
        await setAutoBackupEnabled(enabled: false);
        _snack('Sauvegarde automatique iCloud Drive désactivée.');
      }
      await _refreshAll(silent: true);
    } catch (err) {
      _snack('Erreur iCloud Drive : $err');
    } finally {
      if (mounted) setState(() => _icloudBusy = false);
    }
  }

  String _formatBackupTimestamp(BigInt unixSeconds) {
    final sec = unixSeconds.toInt();
    if (sec <= 0) return '';
    final dt = DateTime.fromMillisecondsSinceEpoch(sec * 1000).toLocal();
    final day = dt.day.toString().padLeft(2, '0');
    final month = dt.month.toString().padLeft(2, '0');
    final hour = dt.hour.toString().padLeft(2, '0');
    final minute = dt.minute.toString().padLeft(2, '0');
    return '$day/$month/${dt.year} $hour:$minute';
  }

  Future<void> _refreshAutofillState() async {
    final supported = await AutofillBridge.isSupported();
    final enabled = supported ? await AutofillBridge.isEnabled() : false;
    if (!mounted) return;
    setState(() {
      _autofillSupported = supported;
      _autofillEnabled = enabled;
    });
  }

  Future<void> _refreshAll({bool silent = false}) async {
    if (!silent) setState(() => _loading = true);
    try {
      // Phase 1: fast core data so Accueil & Éléments render immediately without waiting on audit/backups.
      final accounts = await listAccounts();
      final vaults = await listVaults();
      final status = await currentStatus();
      final allItems = await listItems(vaultId: _selectedVaultId, section: 'all');
      final sectionItems = _section == 'all'
          ? allItems
          : await listItems(vaultId: _selectedVaultId, section: _section);
      final showWebsiteIcons = await BiometricStore.readShowWebsiteIcons();
      final rev = await syncRevision();
      _lastSyncRevision = rev;

      if (!mounted) return;
      setState(() {
        _accounts = accounts;
        _vaults = vaults;
        _allItems = allItems;
        _filteredItems = sectionItems;
        _hasRecovery = status.hasRecoveryCode;
        _showWebsiteIcons = showWebsiteIcons;
        _loading = false;
      });

      unawaited(AutofillBridge.syncFromVault());

      // Phase 2: secondary security, backup & device status data loaded in background.
      final peers = await listPeers();
      final guardians = await listGuardians();
      final guardedVaults = await listGuardedVaults();
      final audit = await securityAudit();
      final hibpEnabled = await BiometricStore.readHibpEnabled();
      final policy = await BiometricStore.readLockPolicy();
      final bioSupported = await BiometricStore.canUseBiometrics();
      final bioLabel = bioSupported ? await BiometricStore.biometricLabel() : 'Face ID';
      final bioPref = await BiometricStore.readBiometricPreference();
      final bioEnabled =
          bioSupported && bioPref != false && await BiometricStore.hasSavedSecret();
      final supported = await AutofillBridge.isSupported();
      final enabled = supported ? await AutofillBridge.isEnabled() : false;
      final icloudPath = await _syncIcloudAutoBackupState();
      final folderBackups = await listFolderBackups();
      final autoBackupEnabled = await getAutoBackupEnabled();

      if (!mounted) return;
      setState(() {
        _peers = peers;
        _guardians = guardians;
        _guardedVaults = guardedVaults;
        _icloudBackupPath = icloudPath;
        _icloudAutoBackup = autoBackupEnabled && icloudPath != null;
        _folderBackups = folderBackups;
        _audit = audit;
        _hibpEnabled = hibpEnabled;
        _lockPolicy = policy;
        _biometricSupported = bioSupported;
        _biometricLabel = bioLabel;
        _biometricEnabled = bioEnabled;
        _autofillSupported = supported;
        _autofillEnabled = enabled;
      });
    } catch (err) {
      if (mounted) {
        setState(() => _loading = false);
        if (!silent) _snack('Erreur de chargement : $err');
      }
    }
  }

  Future<void> _reloadSection() async {
    if (_section == 'all') {
      setState(() => _filteredItems = _allItems);
      return;
    }
    if (_section == 'favorites') {
      setState(() => _filteredItems = _allItems.where((it) => it.favorite).toList());
      return;
    }
    try {
      final items = await listItems(vaultId: _selectedVaultId, section: _section);
      if (!mounted) return;
      setState(() => _filteredItems = items);
    } catch (err) {
      if (mounted) _snack('Impossible de charger les éléments : $err');
    }
  }

  Future<void> _regenPassword() async {
    try {
      final pw = await generatePassword(
        length: BigInt.from(_genLength),
        digits: _genDigits,
        symbols: _genSymbols,
      );
      if (mounted) setState(() => _generatedPassword = pw);
    } catch (err) {
      if (mounted) _snack('Erreur générateur : $err');
    }
  }

  Future<void> _lockNow({bool clearAutofill = false}) async {
    if (clearAutofill) {
      await AutofillBridge.clearIndex();
    }
    try {
      await lockVault();
    } catch (_) {}
    if (mounted) widget.onLocked();
  }

  Future<void> _toggleBiometricUnlock(bool enable) async {
    if (!enable) {
      await BiometricStore.clearSecret(disablePreference: true);
      if (mounted) {
        setState(() => _biometricEnabled = false);
        _snack('Déverrouillage par $_biometricLabel désactivé.');
      }
      return;
    }

    if (await BiometricStore.hasSavedSecret()) {
      await BiometricStore.saveBiometricPreference(true);
      if (mounted) {
        setState(() => _biometricEnabled = true);
        _snack('Déverrouillage par $_biometricLabel activé.');
      }
      return;
    }
    if (!mounted) return;

    final passCtrl = TextEditingController();
    String? dialogError;
    var verifying = false;
    final saved = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setDialogState) => AlertDialog(
          title: Text('Activer $_biometricLabel'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                'Saisissez une dernière fois votre mot de passe maître pour autoriser le déverrouillage rapide par $_biometricLabel.',
              ),
              const SizedBox(height: 12),
              TextField(
                controller: passCtrl,
                obscureText: true,
                autofocus: true,
                decoration: const InputDecoration(
                  labelText: 'Mot de passe maître',
                ),
              ),
              if (dialogError != null) ...[
                const SizedBox(height: 8),
                Text(
                  dialogError!,
                  style: TextStyle(color: Theme.of(ctx).colorScheme.error, fontSize: 13),
                ),
              ],
            ],
          ),
          actions: [
            TextButton(
              onPressed: verifying ? null : () => Navigator.of(ctx).pop(false),
              child: const Text('Annuler'),
            ),
            FilledButton(
              onPressed: verifying
                  ? null
                  : () async {
                      final pw = passCtrl.text;
                      if (pw.isEmpty) {
                        setDialogState(() => dialogError = 'Entrez votre mot de passe maître.');
                        return;
                      }
                      setDialogState(() {
                        verifying = true;
                        dialogError = null;
                      });
                      try {
                        final path = await BiometricStore.defaultVaultPath();
                        await unlockOrCreate(
                          path: path,
                          password: pw,
                          deviceName: BiometricStore.deviceDisplayName(),
                          create: false,
                        );
                      } catch (_) {
                        setDialogState(() {
                          verifying = false;
                          dialogError = 'Mot de passe maître incorrect.';
                        });
                        return;
                      }
                      try {
                        await BiometricStore.saveSecret(pw);
                        if (ctx.mounted) Navigator.of(ctx).pop(true);
                      } catch (err) {
                        setDialogState(() {
                          verifying = false;
                          dialogError = 'Erreur trousseau iOS : $err';
                        });
                      }
                    },
              child: verifying
                  ? const SizedBox(
                      width: 16,
                      height: 16,
                      child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                    )
                  : const Text('Activer'),
            ),
          ],
        ),
      ),
    );
    passCtrl.dispose();
    if (saved == true && mounted) {
      setState(() => _biometricEnabled = true);
      _snack('Déverrouillage par $_biometricLabel activé.');
    }
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 2)),
    );
  }

  Future<void> _showAddGuardianDialog() async {
    final labelCtrl = TextEditingController();
    final cardCtrl = TextEditingController();
    final submitted = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Ajouter un proche gardien'),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              TextField(
                controller: labelCtrl,
                decoration: const InputDecoration(
                  labelText: 'Nom du proche',
                  hintText: 'Ex. Conjoint, Associé, Ami…',
                ),
              ),
              const SizedBox(height: 10),
              TextField(
                controller: cardCtrl,
                maxLines: 3,
                decoration: const InputDecoration(
                  labelText: 'Carte d\'identité LocalVault',
                  hintText: 'Collez ici la carte copiée par votre proche',
                ),
              ),
            ],
          ),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Annuler')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Enregistrer')),
        ],
      ),
    );
    final label = labelCtrl.text.trim();
    final card = cardCtrl.text.trim();
    labelCtrl.dispose();
    cardCtrl.dispose();
    if (submitted != true || card.isEmpty) return;
    try {
      final res = await enrollGuardian(cardJson: card, label: label);
      _snack(
        res.lastPushedUnix != null
            ? 'Proche gardien ajouté et copie chiffrée déposée.'
            : 'Proche gardien ajouté (le dépôt partira dès qu\'il sera en ligne).',
      );
      await _refreshAll();
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _showGuardianRestoreQr(MobileGuardedVaultSummary gv) async {
    try {
      final payload = await createGuardianRestoreQr(ownerEd25519Hex: gv.ownerEd25519Hex);
      if (!mounted) return;
      await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text('Aider ${gv.ownerLabel} à restaurer'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              const Text(
                'Faites scanner ce QR à usage unique (valable 10 min) depuis le nouvel appareil LocalVault de votre proche.',
                style: TextStyle(fontSize: 13),
              ),
              const SizedBox(height: 12),
              Container(
                padding: const EdgeInsets.all(10),
                decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(12)),
                child: QrImageView(data: payload, version: QrVersions.auto, size: 190),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () async {
                await Clipboard.setData(ClipboardData(text: payload));
                _snack('Code de restauration copié.');
              },
              child: const Text('Copier le code'),
            ),
            FilledButton(onPressed: () => Navigator.pop(ctx), child: const Text('Fermer')),
          ],
        ),
      );
    } catch (err) {
      _snack(err.toString());
    }
  }

  String get _currentScopeLabel {
    if (_selectedVaultId == null) return 'Tous les coffres';
    return _vaults.where((v) => v.id == _selectedVaultId).map((v) => v.name).firstOrNull ?? 'LocalVault';
  }

  Future<void> _openWatchtowerSheet() async {
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => WatchtowerSheet(
        initialAudit: _audit,
        hibpEnabled: _hibpEnabled,
        onSetHibpEnabled: (enabled) async {
          await BiometricStore.saveHibpEnabled(enabled);
          if (mounted) setState(() => _hibpEnabled = enabled);
        },
        onAuditMutated: () async {
          final fresh = await securityAudit();
          if (mounted) setState(() => _audit = fresh);
        },
        onOpenItem: (itemId) => _openItem(itemId),
        onOpenSecurityTab: () {
          if (mounted) setState(() => _tab = 2);
        },
        onFeedback: _snack,
      ),
    );
    try {
      final fresh = await securityAudit();
      if (mounted) setState(() => _audit = fresh);
    } catch (_) {}
  }

  Future<void> _openItem(String itemId) async {
    final changed = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemDetailScreen(
          itemId: itemId,
          vaults: _vaults,
          showWebsiteIcons: _showWebsiteIcons,
        ),
      ),
    );
    if (changed == true) {
      await _refreshAll();
    } else {
      try {
        final fresh = await securityAudit();
        if (mounted) setState(() => _audit = fresh);
      } catch (_) {}
    }
  }

  Future<void> _createNewItem() async {
    if (_vaults.isEmpty) return;
    final targetVault = _selectedVaultId ?? _vaults.first.id;
    final saved = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemEditorScreen(initialVaultId: targetVault, vaults: _vaults),
      ),
    );
    if (saved == true) await _refreshAll();
  }

  void _onItemsSearchChanged(String raw) {
    setState(() => _itemsSearchQuery = raw);
  }

  void _resetFiltersAndSearch() {
    _selectedVaultId = null;
    _section = 'all';
    _categoryFilter = 'all';
    _itemsSearchQuery = '';
    _itemsSearchCtrl.clear();
  }

  Future<void> _openAddAccountSheet({String initialTab = 'join'}) async {
    final added = await showModalBottomSheet<MobileAccount>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => AddAccountSheet(
        initialTab: initialTab,
        biometricLabel: _biometricLabel,
      ),
    );
    if (added == null || !mounted) return;
    setState(_resetFiltersAndSearch);
    await _refreshAll();
    _snack('Compte « ${added.name} » ouvert.');
  }

  Future<void> _switchToAccount(MobileAccount account) async {
    try {
      if (account.unlocked) {
        await setActiveAccount(accountId: account.id);
      } else {
        final saved = await BiometricStore.readAccountSecret(account.id);
        var unlocked = false;
        if (saved != null && saved.isNotEmpty) {
          try {
            await unlockSecondaryAccount(
              accountId: account.id,
              password: saved,
              deviceName: BiometricStore.deviceDisplayName(),
            );
            unlocked = true;
          } catch (_) {}
        }
        if (!unlocked) {
          final ok = await _promptUnlockAccount(account);
          if (!ok) return;
        }
      }
      if (!mounted) return;
      setState(_resetFiltersAndSearch);
      await _refreshAll();
      _snack('Compte « ${account.name} » actif.');
    } catch (err) {
      if (mounted) _snack('Impossible d\'ouvrir ce compte : $err');
    }
  }

  Future<bool> _promptUnlockAccount(MobileAccount account) async {
    final passCtrl = TextEditingController();
    var remember = true;
    String? errMsg;
    var busy = false;
    final result = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setLocal) => AlertDialog(
          title: Text('Déverrouiller ${account.name}'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              TextField(
                controller: passCtrl,
                autofocus: true,
                obscureText: true,
                decoration: const InputDecoration(
                  labelText: 'Mot de passe maître',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 8),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text('Mémoriser avec $_biometricLabel', style: const TextStyle(fontSize: 13.5)),
                value: remember,
                onChanged: busy ? null : (v) => setLocal(() => remember = v),
              ),
              if (errMsg != null) ...[
                const SizedBox(height: 6),
                Text(
                  errMsg!,
                  style: TextStyle(color: Theme.of(ctx).colorScheme.error, fontSize: 12.5),
                ),
              ],
            ],
          ),
          actions: [
            TextButton(
              onPressed: busy ? null : () => Navigator.of(ctx).pop(false),
              child: const Text('Annuler'),
            ),
            FilledButton(
              onPressed: busy
                  ? null
                  : () async {
                      final pw = passCtrl.text;
                      if (pw.isEmpty) return;
                      setLocal(() {
                        busy = true;
                        errMsg = null;
                      });
                      try {
                        await unlockSecondaryAccount(
                          accountId: account.id,
                          password: pw,
                          deviceName: BiometricStore.deviceDisplayName(),
                        );
                        if (remember) {
                          try {
                            await BiometricStore.saveAccountSecret(account.id, pw);
                          } catch (_) {}
                        }
                        if (ctx.mounted) Navigator.of(ctx).pop(true);
                      } catch (err) {
                        setLocal(() {
                          busy = false;
                          errMsg = 'Mot de passe incorrect ($err).';
                        });
                      }
                    },
              child: const Text('Déverrouiller'),
            ),
          ],
        ),
      ),
    );
    passCtrl.dispose();
    return result == true;
  }

  Future<void> _confirmRemoveSecondaryAccount(MobileAccount account) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Retirer « ${account.name} » ?'),
        content: const Text(
          'Ce compte sera déconnecté de cet iPhone et son mot de passe mémorisé sera effacé. '
          'Les données synchronisées sur vos autres appareils restent intactes.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(false),
            child: const Text('Annuler'),
          ),
          FilledButton(
            style: FilledButton.styleFrom(
              backgroundColor: Theme.of(ctx).colorScheme.error,
              foregroundColor: Theme.of(ctx).colorScheme.onError,
            ),
            onPressed: () => Navigator.of(ctx).pop(true),
            child: const Text('Retirer'),
          ),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    try {
      await removeSecondaryAccount(accountId: account.id);
      await BiometricStore.clearAccountSecret(account.id);
      if (!mounted) return;
      setState(_resetFiltersAndSearch);
      await _refreshAll();
      _snack('Compte « ${account.name} » retiré.');
    } catch (err) {
      if (mounted) _snack('Impossible de retirer ce compte : $err');
    }
  }

  Future<void> _showVaultSwitcher() async {
    final scheme = Theme.of(context).colorScheme;
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (ctx) => SafeArea(
        child: DraggableScrollableSheet(
          expand: false,
          initialChildSize: 0.65,
          maxChildSize: 0.9,
          minChildSize: 0.4,
          builder: (_, scrollCtrl) => ListView(
            controller: scrollCtrl,
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
            children: [
              const Padding(
                padding: EdgeInsets.only(bottom: 8),
                child: Text('Comptes', style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
              ),
              for (final acc in _accounts)
                ListTile(
                  contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                  leading: CircleAvatar(
                    radius: 18,
                    backgroundColor: accountColorFromKey(acc.color),
                    child: Text(
                      acc.name.isNotEmpty ? acc.name.substring(0, 1).toUpperCase() : 'L',
                      style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w700),
                    ),
                  ),
                  title: Text(acc.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                  subtitle: Text(
                    acc.unlocked
                        ? '${acc.vaultCount} coffre(s) · ${acc.itemCount} élément(s)'
                        : 'Verrouillé · toucher pour déverrouiller',
                  ),
                  trailing: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (acc.active)
                        Icon(Icons.check_circle_rounded, color: scheme.primary)
                      else
                        Icon(
                          acc.unlocked ? Icons.chevron_right_rounded : Icons.lock_outline_rounded,
                          color: scheme.onSurfaceVariant,
                        ),
                      if (!acc.isPrimary)
                        PopupMenuButton<String>(
                          tooltip: 'Options du compte',
                          onSelected: (action) async {
                            Navigator.of(ctx).pop();
                            if (action == 'lock') {
                              await lockSecondaryAccount(accountId: acc.id);
                              await _refreshAll();
                              _snack('Compte « ${acc.name} » verrouillé.');
                            } else if (action == 'remove') {
                              await _confirmRemoveSecondaryAccount(acc);
                            }
                          },
                          itemBuilder: (_) => [
                            if (acc.unlocked)
                              const PopupMenuItem(
                                value: 'lock',
                                child: Text('Verrouiller'),
                              ),
                            const PopupMenuItem(
                              value: 'remove',
                              child: Text('Retirer de cet iPhone'),
                            ),
                          ],
                        ),
                    ],
                  ),
                  onTap: () {
                    Navigator.of(ctx).pop();
                    if (!acc.active) {
                      _switchToAccount(acc);
                    }
                  },
                ),
              const SizedBox(height: 4),
              Row(
                children: [
                  Expanded(
                    child: FilledButton.tonalIcon(
                      onPressed: () {
                        Navigator.of(ctx).pop();
                        _openAddAccountSheet(initialTab: 'join');
                      },
                      icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                      label: const Text('Se connecter'),
                    ),
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: OutlinedButton.icon(
                      onPressed: () {
                        Navigator.of(ctx).pop();
                        _openAddAccountSheet(initialTab: 'create');
                      },
                      icon: const Icon(Icons.person_add_alt_1_rounded, size: 18),
                      label: const Text('Créer'),
                    ),
                  ),
                ],
              ),
              const Padding(
                padding: EdgeInsets.only(top: 16, bottom: 8),
                child: Divider(height: 1),
              ),
              const Padding(
                padding: EdgeInsets.only(bottom: 6),
                child: Text('Coffres', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w700)),
              ),
              ListTile(
                contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                leading: Icon(Icons.all_inclusive_rounded, color: scheme.primary),
                title: const Text('Tous les coffres', style: TextStyle(fontWeight: FontWeight.w600)),
                trailing: _selectedVaultId == null ? Icon(Icons.check_rounded, color: scheme.primary) : null,
                onTap: () {
                  Navigator.of(ctx).pop();
                  setState(() => _selectedVaultId = null);
                  _refreshAll();
                },
              ),
              for (final v in _vaults)
                ListTile(
                  contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                  leading: Icon(v.kind == 'personal' ? Icons.person_rounded : Icons.folder_shared_rounded),
                  title: Text(v.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                  subtitle: Text('${v.itemCount} élément(s)'),
                  trailing: _selectedVaultId == v.id ? Icon(Icons.check_rounded, color: scheme.primary) : null,
                  onTap: () {
                    Navigator.of(ctx).pop();
                    setState(() => _selectedVaultId = v.id);
                    _refreshAll();
                  },
                ),
              const Divider(),
              ListTile(
                contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                leading: const Icon(Icons.create_new_folder_outlined),
                title: const Text('Nouveau coffre'),
                onTap: () {
                  Navigator.of(ctx).pop();
                  _showCreateVaultDialog();
                },
              ),
              ListTile(
                contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                leading: const Icon(Icons.file_upload_outlined),
                title: const Text('Importer un fichier 1Password (.1pux)'),
                onTap: () {
                  Navigator.of(ctx).pop();
                  _import1Pux();
                },
              ),
              ListTile(
                contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                leading: const Icon(Icons.key_rounded),
                title: const Text('Importer des passkeys (1Password iOS / CXF)'),
                onTap: () {
                  Navigator.of(ctx).pop();
                  _importPasskeysCxf();
                },
              ),
            ],
          ),
        ),
      ),
    );
  }

  Future<void> _showCreateVaultDialog() async {
    final ctrl = TextEditingController();
    final name = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Nouveau coffre'),
        content: TextField(
          controller: ctrl,
          autofocus: true,
          decoration: const InputDecoration(labelText: 'Nom du coffre', hintText: 'Travail, Famille…'),
        ),
        actions: [
          TextButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('Annuler')),
          FilledButton(onPressed: () => Navigator.of(ctx).pop(ctrl.text.trim()), child: const Text('Créer')),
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

  Future<void> _import1Pux() async {
    final picked = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['1pux'],
    );
    final filePath = picked.firstOrNull?.path;
    if (filePath == null) return;
    try {
      final preview = await preview1Pux(path: filePath);
      if (!mounted) return;
      final confirm = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Importer depuis 1Password (.1pux)'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text('Coffres détectés : ${preview.vaults.length}'),
              Text('Éléments actifs : ${preview.totalItems}'),
              if (preview.totalArchived > BigInt.zero) Text('Éléments archivés : ${preview.totalArchived}'),
              if (preview.attachmentsSkipped.isNotEmpty)
                Text('Pièces jointes ignorées : ${preview.attachmentsSkipped.length}'),
            ],
          ),
          actions: [
            TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: const Text('Annuler')),
            FilledButton(onPressed: () => Navigator.of(ctx).pop(true), child: const Text('Importer')),
          ],
        ),
      );
      if (confirm != true) return;
      final report = await import1Pux(path: filePath, preserveVaults: true);
      _snack('${report.imported} élément(s) importé(s), ${report.vaultsCreated.length} coffre(s) créé(s).');
      await _refreshAll();
    } catch (err) {
      _snack('Import impossible : $err');
    }
  }

  Future<void> _importPasskeysCxf() async {
    final action = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Importer vos passkeys'),
        content: const Text(
          'Depuis 1Password sur iOS 26+ : ouvrez 1Password > Réglages > Avancé > Exporter > choisissez LocalVault. '
          'Toutes vos passkeys et leurs dates de création seront fusionnées automatiquement sur vos fiches existantes.\n\n'
          'Vous pouvez aussi importer un fichier FIDO CXF (.cxf / .json).',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop('close'),
            child: const Text('Fermer'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop('file'),
            child: const Text('Choisir un fichier .cxf'),
          ),
        ],
      ),
    );
    if (action != 'file') return;
    final picked = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['cxf', 'json'],
    );
    final filePath = picked.firstOrNull?.path;
    if (filePath == null) return;
    try {
      final report = await importCxfFile(path: filePath);
      await _refreshAll();
      unawaited(syncNow().catchError((_) => 0));
      _snack(
        '${report.passkeysImported} passkey(s) importée(s) · ${report.itemsUpdated} fiche(s) enrichie(s).',
      );
    } catch (err) {
      _snack('Import CXF impossible : $err');
    }
  }

  Future<void> _showRecoveryDialog() async {
    try {
      final code = await createRecoveryCode();
      if (!mounted) return;
      setState(() => _hasRecovery = true);
      await showDialog<void>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Code de récupération'),
          content: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Text(
                'Conservez ce code hors ligne. Il permet de réinitialiser votre mot de passe maître sans perdre vos données.',
                style: TextStyle(fontSize: 13),
              ),
              const SizedBox(height: 12),
              SelectableText(
                code,
                style: const TextStyle(fontFamily: 'monospace', fontWeight: FontWeight.w700, fontSize: 14),
              ),
            ],
          ),
          actions: [
            TextButton(
              onPressed: () {
                Clipboard.setData(ClipboardData(text: code));
                _snack('Code copié.');
              },
              child: const Text('Copier'),
            ),
            FilledButton(onPressed: () => Navigator.of(ctx).pop(), child: const Text('J\'ai noté')),
          ],
        ),
      );
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _showAuditItemsSheet(String title, List<String> ids) async {
    final matching = _allItems.where((it) => ids.contains(it.id)).toList();
    if (matching.isEmpty) return;
    await showModalBottomSheet<void>(
      context: context,
      showDragHandle: true,
      isScrollControlled: true,
      builder: (ctx) => SafeArea(
        child: DraggableScrollableSheet(
          expand: false,
          initialChildSize: 0.65,
          maxChildSize: 0.9,
          builder: (_, scrollCtrl) => ListView(
            controller: scrollCtrl,
            padding: const EdgeInsets.fromLTRB(16, 4, 16, 24),
            children: [
              Text(title, style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700)),
              const SizedBox(height: 12),
              for (final item in matching) ...[
                _buildItemTile(item),
                const SizedBox(height: 8),
              ],
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildTopBar() {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final title = ['Accueil', 'Éléments', 'Sécurité'][_tab];

    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 8, 16, 8),
      child: Row(
        children: [
          // Account & vault selector pill on left (aligned with Mac)
          InkWell(
            borderRadius: BorderRadius.circular(20),
            onTap: _showVaultSwitcher,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 4),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  Container(
                    width: 34,
                    height: 34,
                    decoration: BoxDecoration(
                      color: _accounts.length > 1 && _activeAccount != null
                          ? accountColorFromKey(_activeAccount!.color)
                          : scheme.primary.withValues(alpha: 0.16),
                      borderRadius: BorderRadius.circular(10),
                    ),
                    child: _accounts.length > 1 && _activeAccount != null
                        ? Center(
                            child: Text(
                              _activeAccount!.name.isNotEmpty
                                  ? _activeAccount!.name.substring(0, 1).toUpperCase()
                                  : 'L',
                              style: const TextStyle(
                                color: Colors.white,
                                fontWeight: FontWeight.w700,
                                fontSize: 15,
                              ),
                            ),
                          )
                        : Icon(Icons.shield_rounded, color: scheme.primary, size: 19),
                  ),
                  const SizedBox(width: 4),
                  Icon(Icons.keyboard_arrow_down_rounded, size: 20, color: scheme.onSurfaceVariant),
                ],
              ),
            ),
          ),
          Expanded(
            child: Text(
              title,
              textAlign: TextAlign.center,
              style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
            ),
          ),
          _BellHeaderButton(
            count: _audit?.totalAlerts ?? 0,
            severity: (_audit?.criticalCount ?? 0) > 0
                ? 'critical'
                : (_audit?.warningCount ?? 0) > 0
                    ? 'warning'
                    : 'notice',
            isDark: isDark,
            onTap: _openWatchtowerSheet,
          ),
          const SizedBox(width: 8),
          _CircleHeaderButton(
            icon: Icons.lock_outline_rounded,
            tooltip: 'Verrouiller',
            isDark: isDark,
            onTap: () => _lockNow(clearAutofill: true),
          ),
          const SizedBox(width: 8),
          _CircleHeaderButton(
            icon: Icons.add_rounded,
            tooltip: 'Nouvel élément',
            isDark: isDark,
            onTap: _createNewItem,
          ),
        ],
      ),
    );
  }

  Widget _buildItemTile(MobileItemSummary item, {bool showFavBadge = false}) {
    final scheme = Theme.of(context).colorScheme;
    final cat = categoryMetaOf(item.kind);
    return InkWell(
      borderRadius: BorderRadius.circular(12),
      onTap: () => _openItem(item.id),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 11),
        child: Row(
          children: [
            Stack(
              clipBehavior: Clip.none,
              children: [
                ItemBrandBadge(
                  kind: item.kind,
                  title: item.title,
                  urls: item.urls,
                  showWebsiteIcons: _showWebsiteIcons,
                  size: 40,
                  borderRadius: 11,
                ),
                if (showFavBadge || item.favorite)
                  Positioned(
                    right: -3,
                    bottom: -3,
                    child: Container(
                      width: 16,
                      height: 16,
                      decoration: const BoxDecoration(color: Colors.amber, shape: BoxShape.circle),
                      child: const Icon(Icons.star_rounded, size: 11, color: Colors.white),
                    ),
                  ),
              ],
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    item.title,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15),
                  ),
                  const SizedBox(height: 2),
                  Text(
                    item.username.isNotEmpty
                        ? item.username
                        : (item.urls.isNotEmpty ? item.urls.first : cat.label),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            ),
            if (_section != 'trash' && _section != 'archived')
              WatchtowerSeverityBadge(severity: _audit?.itemSeverities[item.id]),
            if (item.hasTotp)
              Container(
                margin: const EdgeInsets.only(right: 6),
                padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 2),
                decoration: BoxDecoration(
                  color: scheme.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(6),
                ),
                child: Text(
                  '2FA',
                  style: TextStyle(
                    fontSize: 10.5,
                    fontWeight: FontWeight.w700,
                    letterSpacing: 0.3,
                    color: scheme.onSurfaceVariant,
                  ),
                ),
              ),
            Icon(Icons.chevron_right_rounded, color: scheme.onSurfaceVariant, size: 20),
          ],
        ),
      ),
    );
  }

  Widget _buildHomeTab() {
    final scheme = Theme.of(context).colorScheme;
    final favorites = _allItems.where((i) => i.favorite).toList();
    final recent = [..._allItems]..sort((a, b) => b.updatedMs.compareTo(a.updatedMs));
    final recentTop = recent.take(6).toList();

    return RefreshIndicator(
      onRefresh: _refreshAll,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(16, 4, 16, 112),
        children: [
          Padding(
            padding: const EdgeInsets.only(left: 4, bottom: 12),
            child: Text(
              _currentScopeLabel,
              style: TextStyle(
                fontSize: 20,
                fontWeight: FontWeight.w700,
                color: scheme.onSurfaceVariant,
              ),
            ),
          ),

          // Quick action card if iOS AutoFill isn't enabled yet
          if (_autofillSupported && !_autofillEnabled) ...[
            Card(
              child: InkWell(
                borderRadius: BorderRadius.circular(16),
                onTap: () async {
                  await Navigator.of(context).push(
                    MaterialPageRoute(builder: (_) => const AutofillSetupScreen()),
                  );
                  await _refreshAutofillState();
                },
                child: Padding(
                  padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
                  child: Row(
                    children: [
                      const Expanded(
                        child: Text(
                          'Activer le remplissage automatique',
                          style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15),
                        ),
                      ),
                      Container(
                        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 5),
                        decoration: BoxDecoration(
                          color: scheme.primary,
                          borderRadius: BorderRadius.circular(20),
                        ),
                        child: const Text(
                          '1 étape',
                          style: TextStyle(color: Colors.white, fontSize: 12.5, fontWeight: FontWeight.w600),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
            const SizedBox(height: 12),
          ],

          // Favorites collapsible card (exact 1Password Home card layout)
          _CollapsibleSectionCard(
            icon: Icons.star_rounded,
            badgeBg: const Color(0xFFF6C667),
            badgeFg: const Color(0xFFB45309),
            title: 'Favoris',
            count: favorites.length,
            expanded: _showFavorites,
            onToggle: () => setState(() => _showFavorites = !_showFavorites),
            emptyLabel: 'Épinglez vos éléments clés en favoris pour un accès instantané.',
            children: [
              for (int i = 0; i < favorites.length; i++) ...[
                if (i > 0) Divider(height: 1, indent: 66, color: scheme.outlineVariant.withValues(alpha: 0.45)),
                _buildItemTile(favorites[i], showFavBadge: true),
              ],
            ],
          ),
          const SizedBox(height: 12),

          // Recently created / modified card
          _CollapsibleSectionCard(
            icon: Icons.history_rounded,
            badgeBg: const Color(0xFF7CC4FA),
            badgeFg: const Color(0xFF003D82),
            title: 'Récemment créé',
            count: recentTop.length,
            expanded: _showRecent,
            onToggle: () => setState(() => _showRecent = !_showRecent),
            emptyLabel: 'Vos derniers éléments apparaîtront ici.',
            children: [
              for (int i = 0; i < recentTop.length; i++) ...[
                if (i > 0) Divider(height: 1, indent: 66, color: scheme.outlineVariant.withValues(alpha: 0.45)),
                _buildItemTile(recentTop[i]),
              ],
            ],
          ),
          const SizedBox(height: 12),

          // Vaults, Accounts & Imports card (aligned with Mac)
          _CollapsibleSectionCard(
            icon: Icons.folder_rounded,
            badgeBg: const Color(0xFF86EFAC),
            badgeFg: const Color(0xFF065F46),
            title: _activeAccount != null && _accounts.length > 1
                ? 'Coffres · ${_activeAccount!.name}'
                : 'Coffres',
            count: _vaults.length,
            expanded: _showVaults,
            onToggle: () => setState(() => _showVaults = !_showVaults),
            emptyLabel: 'Aucun coffre.',
            children: [
              if (_accounts.length > 1) ...[
                Padding(
                  padding: const EdgeInsets.fromLTRB(14, 10, 14, 6),
                  child: SingleChildScrollView(
                    scrollDirection: Axis.horizontal,
                    child: Row(
                      children: [
                        for (final acc in _accounts)
                          Padding(
                            padding: const EdgeInsets.only(right: 8),
                            child: ChoiceChip(
                              avatar: CircleAvatar(
                                backgroundColor: accountColorFromKey(acc.color),
                                child: Text(
                                  acc.name.isNotEmpty ? acc.name.substring(0, 1).toUpperCase() : 'L',
                                  style: const TextStyle(color: Colors.white, fontSize: 10, fontWeight: FontWeight.w700),
                                ),
                              ),
                              label: Text(acc.name),
                              selected: acc.active,
                              onSelected: (_) {
                                if (!acc.active) _switchToAccount(acc);
                              },
                            ),
                          ),
                      ],
                    ),
                  ),
                ),
                Divider(height: 1, color: scheme.outlineVariant.withValues(alpha: 0.45)),
              ],
              for (int i = 0; i < _vaults.length; i++) ...[
                if (i > 0) Divider(height: 1, indent: 66, color: scheme.outlineVariant.withValues(alpha: 0.45)),
                ListTile(
                  leading: Icon(
                    _vaults[i].kind == 'personal' ? Icons.person_rounded : Icons.folder_shared_rounded,
                    color: scheme.primary,
                  ),
                  title: Text(_vaults[i].name, style: const TextStyle(fontWeight: FontWeight.w600)),
                  subtitle: Text('${_vaults[i].itemCount} élément(s)'),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: () {
                    setState(() {
                      _selectedVaultId = _vaults[i].id;
                      _tab = 1;
                    });
                    _refreshAll();
                  },
                ),
              ],
              Divider(height: 1, color: scheme.outlineVariant.withValues(alpha: 0.45)),
              ListTile(
                leading: Icon(Icons.create_new_folder_outlined, color: scheme.primary),
                title: const Text('Nouveau coffre', style: TextStyle(fontWeight: FontWeight.w600)),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _showCreateVaultDialog,
              ),
              Divider(height: 1, indent: 56, color: scheme.outlineVariant.withValues(alpha: 0.45)),
              ListTile(
                leading: const Icon(Icons.qr_code_scanner_rounded, color: Color(0xFF10B981)),
                title: const Text('Se connecter à un compte', style: TextStyle(fontWeight: FontWeight.w600)),
                subtitle: const Text('Scanner un QR code ou coller un code d\'appairage'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () => _openAddAccountSheet(initialTab: 'join'),
              ),
              Divider(height: 1, indent: 56, color: scheme.outlineVariant.withValues(alpha: 0.45)),
              ListTile(
                leading: const Icon(Icons.person_add_alt_1_rounded, color: Color(0xFF6366F1)),
                title: const Text('Créer un autre compte', style: TextStyle(fontWeight: FontWeight.w600)),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () => _openAddAccountSheet(initialTab: 'create'),
              ),
              Divider(height: 1, color: scheme.outlineVariant.withValues(alpha: 0.45)),
              ListTile(
                leading: Icon(Icons.file_upload_outlined, color: scheme.primary),
                title: const Text('Importer 1Password (.1pux)', style: TextStyle(fontWeight: FontWeight.w600)),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _import1Pux,
              ),
              Divider(height: 1, indent: 56, color: scheme.outlineVariant.withValues(alpha: 0.45)),
              ListTile(
                leading: const Icon(Icons.key_rounded, color: Color(0xFF6852D6)),
                title: const Text('Importer des passkeys (1Password iOS / CXF)', style: TextStyle(fontWeight: FontWeight.w600)),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _importPasskeysCxf,
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildItemsTab() {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final needle = _itemsSearchQuery.trim();
    final byCategory = _categoryFilter == 'all'
        ? _filteredItems
        : _filteredItems.where((it) => it.kind == _categoryFilter).toList();
    final displayed = rankItemsForSearch(byCategory, needle);

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
          child: TextField(
            controller: _itemsSearchCtrl,
            textInputAction: TextInputAction.search,
            onChanged: _onItemsSearchChanged,
            decoration: InputDecoration(
              hintText: 'Rechercher dans $_currentScopeLabel…',
              prefixIcon: const Icon(Icons.search_rounded, size: 21),
              suffixIcon: _itemsSearchQuery.isNotEmpty
                  ? IconButton(
                      icon: const Icon(Icons.close_rounded, size: 19),
                      tooltip: 'Effacer',
                      onPressed: () {
                        _itemsSearchCtrl.clear();
                        _onItemsSearchChanged('');
                      },
                    )
                  : null,
              filled: true,
              fillColor: isDark ? const Color(0xFF1D2028) : scheme.surfaceContainerHighest.withValues(alpha: 0.65),
              contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
              border: OutlineInputBorder(
                borderRadius: BorderRadius.circular(14),
                borderSide: BorderSide.none,
              ),
            ),
          ),
        ),
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.fromLTRB(16, 0, 16, 6),
          child: Row(
            children: [
              _filterChip('Tous', 'all', isSection: true),
              _filterChip('Favoris', 'favorites', isSection: true),
              _filterChip('Archivé', 'archived', isSection: true),
              _filterChip('Corbeille', 'trash', isSection: true),
            ],
          ),
        ),
        if (_section == 'all')
          SingleChildScrollView(
            scrollDirection: Axis.horizontal,
            padding: const EdgeInsets.fromLTRB(16, 0, 16, 8),
            child: Row(
              children: [
                _catChip('Toutes catégories', 'all'),
                for (final cat in kCategories) _catChip(cat.label, cat.id),
              ],
            ),
          ),
        Expanded(
          child: _loading
              ? const Center(child: CircularProgressIndicator())
              : displayed.isEmpty
                  ? Center(
                      child: Padding(
                        padding: const EdgeInsets.all(32),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(
                              needle.isNotEmpty ? Icons.search_off_rounded : Icons.lock_open_rounded,
                              size: 48,
                              color: scheme.onSurfaceVariant,
                            ),
                            const SizedBox(height: 10),
                            Text(
                              needle.isNotEmpty
                                  ? 'Aucun résultat pour « ${_itemsSearchQuery.trim()} »'
                                  : 'Aucun élément ici',
                              textAlign: TextAlign.center,
                              style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 16),
                            ),
                            const SizedBox(height: 10),
                            if (needle.isNotEmpty)
                              TextButton(
                                onPressed: () {
                                  _itemsSearchCtrl.clear();
                                  _onItemsSearchChanged('');
                                },
                                child: const Text('Effacer la recherche'),
                              )
                            else
                              FilledButton.icon(
                                onPressed: _createNewItem,
                                icon: const Icon(Icons.add_rounded),
                                label: const Text('Nouvel élément'),
                              ),
                          ],
                        ),
                      ),
                    )
                  : RefreshIndicator(
                      onRefresh: _refreshAll,
                      child: ListView.separated(
                        keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
                        padding: const EdgeInsets.fromLTRB(16, 4, 16, 112),
                        itemCount: displayed.length,
                        separatorBuilder: (_, _) => const SizedBox(height: 8),
                        itemBuilder: (_, idx) => Card(child: _buildItemTile(displayed[idx])),
                      ),
                    ),
        ),
      ],
    );
  }

  Widget _filterChip(String label, String value, {required bool isSection}) {
    final selected = _section == value;
    return Padding(
      padding: const EdgeInsets.only(right: 8),
      child: ChoiceChip(
        label: Text(label),
        selected: selected,
        onSelected: (_) {
          setState(() => _section = value);
          _reloadSection();
        },
      ),
    );
  }

  Widget _catChip(String label, String value) {
    final selected = _categoryFilter == value;
    return Padding(
      padding: const EdgeInsets.only(right: 8),
      child: FilterChip(
        label: Text(label, style: const TextStyle(fontSize: 12.5)),
        selected: selected,
        onSelected: (_) => setState(() => _categoryFilter = value),
      ),
    );
  }

  Widget _buildSecurityTab() {
    final scheme = Theme.of(context).colorScheme;
    final audit = _audit;

    return RefreshIndicator(
      onRefresh: _refreshAll,
      child: ListView(
        padding: const EdgeInsets.fromLTRB(16, 4, 16, 112),
        children: [
          // Local Watchtower security score
          if (audit != null) ...[
            Card(
              child: Padding(
                padding: const EdgeInsets.all(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Container(
                          width: 48,
                          height: 48,
                          decoration: BoxDecoration(
                            color: (audit.score >= 80 ? Colors.green : Colors.orange).withValues(alpha: 0.14),
                            borderRadius: BorderRadius.circular(14),
                          ),
                          alignment: Alignment.center,
                          child: Text(
                            '${audit.score}',
                            style: TextStyle(
                              fontSize: 20,
                              fontWeight: FontWeight.w800,
                              color: audit.score >= 80 ? Colors.green.shade700 : Colors.orange.shade800,
                            ),
                          ),
                        ),
                        const SizedBox(width: 14),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              const Text('Bilan de sécurité local', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 16)),
                              Text(
                                '${audit.totalLogins} identifiant(s) analysé(s) en Rust sur cet appareil',
                                style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 12),
                    if (audit.breachedCount > 0)
                      _AuditRow(
                        icon: Icons.gpp_bad_rounded,
                        color: const Color(0xFFE11D48),
                        label: 'Mots de passe compromis (fuite)',
                        count: audit.breachedCount,
                        onTap: _openWatchtowerSheet,
                      ),
                    _AuditRow(
                      icon: Icons.warning_amber_rounded,
                      color: Colors.red.shade600,
                      label: 'Mots de passe faibles',
                      count: audit.weakIds.length,
                      onTap: audit.weakIds.isEmpty
                          ? null
                          : () => _showAuditItemsSheet('Mots de passe faibles', audit.weakIds),
                    ),
                    _AuditRow(
                      icon: Icons.copy_all_rounded,
                      color: Colors.orange.shade700,
                      label: 'Mots de passe réutilisés',
                      count: audit.reusedIds.length,
                      onTap: audit.reusedIds.isEmpty
                          ? null
                          : () => _showAuditItemsSheet('Mots de passe réutilisés', audit.reusedIds),
                    ),
                    _AuditRow(
                      icon: Icons.verified_user_outlined,
                      color: scheme.primary,
                      label: '2FA disponible (annuaire ${audit.tfaDomainCount} sites)',
                      count: audit.twoFaAvailableCount,
                      onTap: audit.twoFaAvailableCount == 0
                          ? null
                          : () {
                              final ids = audit.alerts
                                  .where((a) => a.kind == 'two_fa_available' && a.itemId != null)
                                  .map((a) => a.itemId!)
                                  .toList();
                              _showAuditItemsSheet('2FA disponible', ids);
                            },
                    ),
                    const SizedBox(height: 10),
                    Row(
                      children: [
                        Expanded(
                          child: FilledButton.tonalIcon(
                            onPressed: _openWatchtowerSheet,
                            icon: const Icon(Icons.notifications_outlined, size: 18),
                            label: Text(
                              audit.totalAlerts > 0
                                  ? 'Alertes (${audit.totalAlerts}) & Journal'
                                  : 'Alertes & Journal',
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 14),
          ],

          // P2P & remote E2EE sync card
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const Text('Synchronisation et appareillage', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15.5)),
                  const SizedBox(height: 4),
                  Text(
                    'Synchronisez votre Mac et votre iPhone en Wi-Fi local ou à distance via relais chiffré, sans serveur cloud.',
                    style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                  ),
                  const SizedBox(height: 12),
                  Row(
                    children: [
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
                          icon: const Icon(Icons.sync_rounded, size: 18),
                          label: const Text('Synchroniser'),
                        ),
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: OutlinedButton.icon(
                          onPressed: () async {
                            final scanned = await Navigator.of(context).push<String>(
                              MaterialPageRoute(
                                fullscreenDialog: true,
                                builder: (_) => const QrScannerScreen(title: 'Scanner un appareil'),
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
                          icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                          label: const Text('Scanner QR'),
                        ),
                      ),
                    ],
                  ),
                  const SizedBox(height: 10),
                  OutlinedButton.icon(
                    onPressed: () async {
                      try {
                        final pairing = await getPairingPayload();
                        if (mounted) setState(() => _pairingPayload = pairing);
                      } catch (err) {
                        _snack(err.toString());
                      }
                    },
                    icon: const Icon(Icons.qr_code_2_rounded, size: 18),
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
                    TextButton.icon(
                      onPressed: () async {
                        await Clipboard.setData(ClipboardData(text: _pairingPayload));
                        _snack('Code de connexion copié.');
                      },
                      icon: const Icon(Icons.copy_rounded, size: 16),
                      label: const Text('Copier le code texte'),
                    ),
                  ],
                  if (_peers.isNotEmpty) ...[
                    const SizedBox(height: 10),
                    Text(
                      'Appareils connectés (${_peers.length})',
                      style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                    ),
                    for (final p in _peers)
                      Padding(
                        padding: const EdgeInsets.only(top: 6),
                        child: Row(
                          children: [
                            Expanded(
                              child: Text(
                                '• ${p.deviceName}',
                                style: TextStyle(fontSize: 13.5, color: scheme.onSurface),
                              ),
                            ),
                            TextButton(
                              onPressed: () async {
                                final ok = await showDialog<bool>(
                                  context: context,
                                  builder: (ctx) => AlertDialog(
                                    title: const Text('Révoquer cet appareil ?'),
                                    content: Text(
                                      '« ${p.deviceName} » sera retiré de la synchro et toutes les clés de vos coffres seront renouvelées immédiatement.',
                                    ),
                                    actions: [
                                      TextButton(
                                        onPressed: () => Navigator.pop(ctx, false),
                                        child: const Text('Annuler'),
                                      ),
                                      FilledButton(
                                        onPressed: () => Navigator.pop(ctx, true),
                                        child: const Text('Révoquer'),
                                      ),
                                    ],
                                  ),
                                );
                                if (ok != true) return;
                                try {
                                  final rotated = await revokePeer(endpointId: p.endpointId);
                                  _snack('Appareil révoqué ($rotated coffre(s) renouvelé(s)).');
                                  await _refreshAll();
                                } catch (err) {
                                  _snack(err.toString());
                                }
                              },
                              child: Text('Révoquer', style: TextStyle(color: scheme.error)),
                            ),
                          ],
                        ),
                      ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 14),

          // Encrypted off-device backup & P2P Guardians card
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const Text(
                    'Sauvegarde & Proches gardiens',
                    style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15.5),
                  ),
                  const SizedBox(height: 4),
                  Text(
                    'Protégez votre coffre en cas de vol total : sauvegardez automatiquement dans iCloud Drive (5 instantanés chiffrés .lvbk en rotation), exportez manuellement, ou confiez une copie illisible à un proche gardien P2P.',
                    style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                  ),
                  const SizedBox(height: 10),
                  SwitchListTile(
                    contentPadding: EdgeInsets.zero,
                    dense: true,
                    title: const Text(
                      'Sauvegarde auto iCloud Drive',
                      style: TextStyle(fontWeight: FontWeight.w600, fontSize: 14),
                    ),
                    subtitle: Text(
                      _icloudBackupPath == null
                          ? 'Activez iCloud Drive dans Réglages iOS pour la sauvegarde automatique.'
                          : (_icloudAutoBackup
                              ? 'Actif (${_folderBackups.length} instantané(s) .lvbk chiffrés)'
                              : 'Désactivé (dossier LocalVault prêt dans iCloud Drive)'),
                      style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant),
                    ),
                    value: _icloudAutoBackup,
                    onChanged: (_icloudBackupPath == null || _icloudBusy)
                        ? null
                        : _toggleIcloudAutoBackup,
                  ),
                  if (_icloudAutoBackup) ...[
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            _folderBackups.isEmpty
                                ? 'Aucun instantané dans iCloud Drive'
                                : 'Derniers instantanés (${_folderBackups.length}/5)',
                            style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 12.5),
                          ),
                        ),
                        TextButton(
                          onPressed: _icloudBusy
                              ? null
                              : () async {
                                  setState(() => _icloudBusy = true);
                                  try {
                                    await backupFolderNow();
                                    _snack('Instantané chiffré enregistré dans iCloud Drive.');
                                    await _refreshAll(silent: true);
                                  } catch (err) {
                                    _snack('Erreur sauvegarde iCloud : $err');
                                  } finally {
                                    if (mounted) setState(() => _icloudBusy = false);
                                  }
                                },
                          child: const Text('Sauvegarder'),
                        ),
                      ],
                    ),
                    for (final snap in _folderBackups.take(3))
                      Padding(
                        padding: const EdgeInsets.only(bottom: 4),
                        child: Row(
                          children: [
                            Icon(Icons.cloud_done_outlined, size: 15, color: scheme.primary),
                            const SizedBox(width: 6),
                            Expanded(
                              child: Text(
                                snap.fileName,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: const TextStyle(fontSize: 12),
                              ),
                            ),
                            const SizedBox(width: 6),
                            Text(
                              '${(snap.sizeBytes.toInt() / 1024).round()} Ko · ${_formatBackupTimestamp(snap.modifiedUnix)}',
                              style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant),
                            ),
                          ],
                        ),
                      ),
                  ],
                  const SizedBox(height: 10),
                  FilledButton.icon(
                    onPressed: () async {
                      try {
                        final bytes = await exportAutoBackupBytes();
                        final stamp = DateTime.now().millisecondsSinceEpoch;
                        final saved = await FilePicker.saveFile(
                          dialogTitle: 'Enregistrer la sauvegarde chiffrée (.lvbk)',
                          fileName: 'localvault-$stamp.lvbk',
                          bytes: bytes,
                        );
                        if (saved != null) {
                          _snack('Sauvegarde chiffrée .lvbk enregistrée.');
                        }
                      } catch (err) {
                        _snack(err.toString());
                      }
                    },
                    icon: const Icon(Icons.cloud_upload_outlined, size: 18),
                    label: const Text(
                      'Exporter une sauvegarde .lvbk',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  if (Platform.isIOS) ...[
                    const SizedBox(height: 8),
                    OutlinedButton.icon(
                      onPressed: () async {
                        try {
                          final supported = await CredentialExchangeBridge.canExport();
                          if (!supported) {
                            _snack(
                              'Le transfert direct nécessite iOS 26+. Utilisez l\'export .cxf ci-dessous.',
                            );
                            return;
                          }
                          final exported = await exportCxfJson();
                          final ok = await CredentialExchangeBridge.exportCxfPayload(
                            exported.json,
                          );
                          if (ok) {
                            final pkNote = exported.passkeysExported > BigInt.zero
                                ? ' (dont ${exported.passkeysExported} clé(s) d\'accès)'
                                : '';
                            _snack(
                              '${exported.itemsExported} élément(s) transféré(s)$pkNote.',
                            );
                          }
                        } catch (err) {
                          _snack(err.toString());
                        }
                      },
                      icon: const Icon(Icons.swap_horiz_rounded, size: 18),
                      label: const Text(
                        'Transférer vers 1Password / autre app',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                    ),
                  ],
                  const SizedBox(height: 8),
                  OutlinedButton.icon(
                    onPressed: () async {
                      final confirmed = await showDialog<bool>(
                        context: context,
                        builder: (ctx) => AlertDialog(
                          title: const Text('Exporter en FIDO CXF (.cxf) ?'),
                          content: const Text(
                            'Ce fichier portable contient vos mots de passe, codes 2FA et clés d\'accès (passkeys) en clair au format standard FIDO CXF v1.0. Supprimez-le juste après l\'import.',
                          ),
                          actions: [
                            TextButton(
                              onPressed: () => Navigator.of(ctx).pop(false),
                              child: const Text('Annuler'),
                            ),
                            FilledButton(
                              onPressed: () => Navigator.of(ctx).pop(true),
                              child: const Text('Exporter .cxf'),
                            ),
                          ],
                        ),
                      );
                      if (confirmed != true) return;
                      try {
                        final exported = await exportCxfJson();
                        final stamp = DateTime.now().millisecondsSinceEpoch;
                        final saved = await FilePicker.saveFile(
                          dialogTitle: 'Enregistrer l\'export FIDO CXF (.cxf)',
                          fileName: 'localvault-$stamp.cxf',
                          bytes: Uint8List.fromList(utf8.encode(exported.json)),
                        );
                        if (saved != null) {
                          final pkNote = exported.passkeysExported > BigInt.zero
                              ? ' dont ${exported.passkeysExported} clé(s) d\'accès'
                              : '';
                          _snack(
                            'Export .cxf enregistré (${exported.itemsExported} élément(s)$pkNote).',
                          );
                        }
                      } catch (err) {
                        _snack(err.toString());
                      }
                    },
                    icon: const Icon(Icons.key_outlined, size: 18),
                    label: const Text(
                      'Exporter FIDO CXF (.cxf) + clés d\'accès',
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                    ),
                  ),
                  const SizedBox(height: 10),
                  Row(
                    children: [
                      Expanded(
                        child: OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 12),
                          ),
                          onPressed: () async {
                            try {
                              final card = await getIdentityCard();
                              await Clipboard.setData(ClipboardData(text: card));
                              _snack('Carte d\'identité copiée.');
                            } catch (err) {
                              _snack(err.toString());
                            }
                          },
                          icon: const Icon(Icons.badge_outlined, size: 18),
                          label: const Text(
                            'Ma carte',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: OutlinedButton.icon(
                          style: OutlinedButton.styleFrom(
                            padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 12),
                          ),
                          onPressed: _showAddGuardianDialog,
                          icon: const Icon(Icons.shield_outlined, size: 18),
                          label: const Text(
                            'Gardien',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                        ),
                      ),
                    ],
                  ),
                  if (_guardians.isNotEmpty) ...[
                    const SizedBox(height: 12),
                    Row(
                      children: [
                        Expanded(
                          child: Text(
                            'Mes proches gardiens (${_guardians.length})',
                            style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                          ),
                        ),
                        TextButton(
                          onPressed: () async {
                            try {
                              final okCount = await pushToGuardians();
                              _snack('$okCount/${_guardians.length} gardien(s) mis à jour.');
                              await _refreshAll();
                            } catch (err) {
                              _snack(err.toString());
                            }
                          },
                          child: const Text('Mettre à jour'),
                        ),
                      ],
                    ),
                    for (final g in _guardians)
                      Padding(
                        padding: const EdgeInsets.only(top: 6),
                        child: Row(
                          children: [
                            Expanded(
                              child: Column(
                                crossAxisAlignment: CrossAxisAlignment.start,
                                children: [
                                  Text(
                                    '${g.label} (${g.deviceName})',
                                    style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13.5),
                                  ),
                                  Text(
                                    g.lastPushedUnix != null
                                        ? 'Copie chiffrée déposée (${((g.lastBlobBytes ?? BigInt.zero).toInt() / 1024).round()} Ko)'
                                        : (g.lastError ?? 'En attente du premier dépôt'),
                                    style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant),
                                  ),
                                ],
                              ),
                            ),
                            TextButton(
                              onPressed: () async {
                                try {
                                  await revokeGuardian(endpointId: g.endpointId);
                                  _snack('Proche gardien révoqué.');
                                  await _refreshAll();
                                } catch (err) {
                                  _snack(err.toString());
                                }
                              },
                              child: Text('Révoquer', style: TextStyle(color: scheme.error)),
                            ),
                          ],
                        ),
                      ),
                  ],
                  if (_guardedVaults.isNotEmpty) ...[
                    const SizedBox(height: 12),
                    Text(
                      'Coffres que j\'héberge (${_guardedVaults.length})',
                      style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                    ),
                    for (final gv in _guardedVaults)
                      Padding(
                        padding: const EdgeInsets.only(top: 6),
                        child: Row(
                          children: [
                            Expanded(
                              child: Text(
                                '${gv.ownerLabel} (${(gv.sizeBytes.toInt() / 1024).round()} Ko)',
                                style: const TextStyle(fontSize: 13.5),
                              ),
                            ),
                            TextButton(
                              onPressed: () => _showGuardianRestoreQr(gv),
                              child: const Text('Aider (QR)'),
                            ),
                            IconButton(
                              icon: Icon(Icons.delete_outline_rounded, size: 18, color: scheme.error),
                              onPressed: () async {
                                try {
                                  await deleteGuardedVault(ownerEd25519Hex: gv.ownerEd25519Hex);
                                  _snack('Sauvegarde hébergée supprimée.');
                                  await _refreshAll();
                                } catch (err) {
                                  _snack(err.toString());
                                }
                              },
                            ),
                          ],
                        ),
                      ),
                  ],
                ],
              ),
            ),
          ),
          const SizedBox(height: 14),

          // Rust Password Generator card
          Card(
            child: Padding(
              padding: const EdgeInsets.all(16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const Text('Générateur de mot de passe', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15.5)),
                  const SizedBox(height: 10),
                  Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(
                      color: scheme.surfaceContainerHighest.withValues(alpha: 0.45),
                      borderRadius: BorderRadius.circular(12),
                    ),
                    child: SelectableText(
                      _generatedPassword,
                      style: const TextStyle(fontFamily: 'monospace', fontSize: 15.5, fontWeight: FontWeight.w600),
                    ),
                  ),
                  const SizedBox(height: 8),
                  Row(
                    children: [
                      Text('Longueur : $_genLength', style: const TextStyle(fontSize: 13)),
                      Expanded(
                        child: Slider(
                          value: _genLength.toDouble(),
                          min: 12,
                          max: 40,
                          divisions: 28,
                          onChanged: (v) {
                            setState(() => _genLength = v.round());
                            _regenPassword();
                          },
                        ),
                      ),
                    ],
                  ),
                  Row(
                    children: [
                      Expanded(
                        child: CheckboxListTile(
                          dense: true,
                          contentPadding: EdgeInsets.zero,
                          title: const Text('Chiffres', style: TextStyle(fontSize: 13)),
                          value: _genDigits,
                          onChanged: (v) {
                            setState(() => _genDigits = v ?? true);
                            _regenPassword();
                          },
                        ),
                      ),
                      Expanded(
                        child: CheckboxListTile(
                          dense: true,
                          contentPadding: EdgeInsets.zero,
                          title: const Text('Symboles', style: TextStyle(fontSize: 13)),
                          value: _genSymbols,
                          onChanged: (v) {
                            setState(() => _genSymbols = v ?? true);
                            _regenPassword();
                          },
                        ),
                      ),
                    ],
                  ),
                  Row(
                    children: [
                      Expanded(
                        child: OutlinedButton.icon(
                          onPressed: _regenPassword,
                          icon: const Icon(Icons.refresh_rounded, size: 18),
                          label: const Text('Régénérer'),
                        ),
                      ),
                      const SizedBox(width: 10),
                      Expanded(
                        child: FilledButton.icon(
                          onPressed: () {
                            Clipboard.setData(ClipboardData(text: _generatedPassword));
                            _snack('Mot de passe copié.');
                          },
                          icon: const Icon(Icons.copy_rounded, size: 18),
                          label: const Text('Copier'),
                        ),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 14),

          // Device security settings card
          Card(
            child: Column(
              children: [
                if (_autofillSupported) ...[
                  ListTile(
                    leading: Icon(
                      Icons.password_rounded,
                      color: _autofillEnabled ? Colors.green.shade700 : scheme.primary,
                    ),
                    title: const Text('Remplissage automatique iOS'),
                    subtitle: Text(_autofillEnabled ? 'Activé dans Safari et les apps' : 'Appuyez pour activer'),
                    trailing: const Icon(Icons.chevron_right_rounded),
                    onTap: () async {
                      await Navigator.of(context).push(
                        MaterialPageRoute(builder: (_) => const AutofillSetupScreen()),
                      );
                      await _refreshAutofillState();
                    },
                  ),
                  const Divider(height: 1),
                ],
                if (_biometricSupported) ...[
                  SwitchListTile.adaptive(
                    secondary: const Icon(Icons.face_rounded),
                    title: Text('Déverrouillage par $_biometricLabel'),
                    subtitle: Text(
                      _biometricEnabled
                          ? 'Activé dès que LocalVault se verrouille'
                          : 'Mot de passe maître demandé à chaque ouverture',
                    ),
                    value: _biometricEnabled,
                    onChanged: _toggleBiometricUnlock,
                  ),
                  const Divider(height: 1),
                ],
                SwitchListTile.adaptive(
                  secondary: const Icon(Icons.palette_outlined),
                  title: const Text('Afficher les logos des sites web'),
                  subtitle: const Text(
                    'Logos locaux (Instagram, Google, Microsoft…) et initiales colorées, hors ligne',
                  ),
                  value: _showWebsiteIcons,
                  onChanged: (value) async {
                    setState(() => _showWebsiteIcons = value);
                    try {
                      await BiometricStore.saveShowWebsiteIcons(value);
                    } catch (_) {}
                  },
                ),
                const Divider(height: 1),
                ListTile(
                  leading: const Icon(Icons.lock_clock_rounded),
                  title: const Text('Mode de verrouillage'),
                  subtitle: Text(_lockPolicy == LockPolicy.strict ? 'Strict (immédiat)' : 'Équilibré (10 minutes)'),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: () async {
                    await Navigator.of(context).push(
                      MaterialPageRoute(
                        builder: (ctx) => LockPolicyScreen(
                          initialPolicy: _lockPolicy,
                          onSaved: (policy) {
                            setState(() => _lockPolicy = policy);
                            Navigator.of(ctx).pop();
                            _snack('Mode de verrouillage enregistré.');
                          },
                        ),
                      ),
                    );
                  },
                ),
                const Divider(height: 1),
                ListTile(
                  leading: const Icon(Icons.vpn_key_rounded),
                  title: const Text('Code de récupération (160 bits)'),
                  subtitle: Text(_hasRecovery ? 'Actif' : 'Non généré'),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: _showRecoveryDialog,
                ),
                const Divider(height: 1),
                ListTile(
                  leading: Icon(Icons.lock_rounded, color: scheme.error),
                  title: Text('Verrouiller LocalVault', style: TextStyle(color: scheme.error, fontWeight: FontWeight.w600)),
                  onTap: () => _lockNow(clearAutofill: true),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  /// Floating iOS 26 pill navigation bar (inline search lives directly at the top of Éléments).
  Widget _buildFloatingBottomBar() {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final pillBg = isDark ? const Color(0xEE1D2028) : const Color(0xF5FFFFFF);
    final borderCol = isDark ? Colors.white.withValues(alpha: 0.12) : Colors.black.withValues(alpha: 0.08);

    return SafeArea(
      top: false,
      child: Padding(
        padding: const EdgeInsets.fromLTRB(28, 0, 28, 12),
        child: Container(
          height: 62,
          padding: const EdgeInsets.all(5),
          decoration: BoxDecoration(
            color: pillBg,
            borderRadius: BorderRadius.circular(34),
            border: Border.all(color: borderCol),
            boxShadow: [
              BoxShadow(
                color: Colors.black.withValues(alpha: isDark ? 0.38 : 0.1),
                blurRadius: 18,
                offset: const Offset(0, 6),
              ),
            ],
          ),
          child: Row(
            children: [
              _PillTabItem(
                icon: Icons.home_rounded,
                label: 'Accueil',
                selected: _tab == 0,
                scheme: scheme,
                isDark: isDark,
                onTap: () => setState(() => _tab = 0),
              ),
              _PillTabItem(
                icon: Icons.view_agenda_rounded,
                label: 'Éléments',
                selected: _tab == 1,
                scheme: scheme,
                isDark: isDark,
                onTap: () => setState(() => _tab = 1),
              ),
              _PillTabItem(
                icon: Icons.security_rounded,
                label: 'Sécurité',
                selected: _tab == 2,
                scheme: scheme,
                isDark: isDark,
                onTap: () => setState(() => _tab = 2),
              ),
            ],
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final activePage = switch (_tab) {
      0 => _buildHomeTab(),
      1 => _buildItemsTab(),
      _ => _buildSecurityTab(),
    };

    return Scaffold(
      body: SafeArea(
        bottom: false,
        child: Stack(
          children: [
            Column(
              children: [
                _buildTopBar(),
                Expanded(child: activePage),
              ],
            ),
            Positioned(
              left: 0,
              right: 0,
              bottom: 0,
              child: _buildFloatingBottomBar(),
            ),
          ],
        ),
      ),
    );
  }
}

class _CircleHeaderButton extends StatelessWidget {
  final IconData icon;
  final String tooltip;
  final bool isDark;
  final VoidCallback onTap;

  const _CircleHeaderButton({
    required this.icon,
    required this.tooltip,
    required this.isDark,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Tooltip(
      message: tooltip,
      child: Material(
        color: isDark ? const Color(0xFF1F222A) : Colors.white,
        shape: CircleBorder(
          side: BorderSide(
            color: isDark ? Colors.white12 : Colors.black.withValues(alpha: 0.08),
          ),
        ),
        child: InkWell(
          customBorder: const CircleBorder(),
          onTap: onTap,
          child: SizedBox(
            width: 40,
            height: 40,
            child: Icon(icon, size: 20),
          ),
        ),
      ),
    );
  }
}

class _BellHeaderButton extends StatelessWidget {
  final int count;
  final String severity;
  final bool isDark;
  final VoidCallback onTap;

  const _BellHeaderButton({
    required this.count,
    required this.severity,
    required this.isDark,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final badgeColor = watchtowerSeverityColor(severity);
    return Stack(
      clipBehavior: Clip.none,
      children: [
        _CircleHeaderButton(
          icon: Icons.notifications_outlined,
          tooltip: count > 0
              ? 'Centre de sécurité · $count alerte${count > 1 ? 's' : ''}'
              : 'Centre de sécurité & Journal',
          isDark: isDark,
          onTap: onTap,
        ),
        if (count > 0)
          Positioned(
            right: -2,
            top: -2,
            child: IgnorePointer(
              child: Container(
                constraints: const BoxConstraints(minWidth: 18, minHeight: 18),
                padding: const EdgeInsets.symmetric(horizontal: 4),
                decoration: BoxDecoration(
                  color: badgeColor,
                  borderRadius: BorderRadius.circular(999),
                  border: Border.all(
                    color: isDark ? const Color(0xFF14161C) : const Color(0xFFF6F7FB),
                    width: 1.5,
                  ),
                ),
                alignment: Alignment.center,
                child: Text(
                  count > 99 ? '99+' : '$count',
                  style: const TextStyle(
                    color: Colors.white,
                    fontSize: 10,
                    fontWeight: FontWeight.w800,
                    height: 1.1,
                  ),
                ),
              ),
            ),
          ),
      ],
    );
  }
}

class _CollapsibleSectionCard extends StatelessWidget {
  final IconData icon;
  final Color badgeBg;
  final Color badgeFg;
  final String title;
  final int count;
  final bool expanded;
  final VoidCallback onToggle;
  final String emptyLabel;
  final List<Widget> children;

  const _CollapsibleSectionCard({
    required this.icon,
    required this.badgeBg,
    required this.badgeFg,
    required this.title,
    required this.count,
    required this.expanded,
    required this.onToggle,
    required this.emptyLabel,
    required this.children,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          InkWell(
            borderRadius: BorderRadius.circular(16),
            onTap: onToggle,
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 13),
              child: Row(
                children: [
                  Container(
                    width: 34,
                    height: 34,
                    decoration: BoxDecoration(color: badgeBg, shape: BoxShape.circle),
                    child: Icon(icon, color: badgeFg, size: 19),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: Text(title, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 16)),
                  ),
                  if (count > 0)
                    Padding(
                      padding: const EdgeInsets.only(right: 6),
                      child: Text('$count', style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13.5)),
                    ),
                  Icon(
                    expanded ? Icons.keyboard_arrow_down_rounded : Icons.chevron_right_rounded,
                    color: scheme.primary,
                  ),
                ],
              ),
            ),
          ),
          if (expanded) ...[
            if (children.isEmpty)
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 0, 16, 14),
                child: Text(emptyLabel, style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant)),
              )
            else
              ...children,
          ],
        ],
      ),
    );
  }
}

class _PillTabItem extends StatelessWidget {
  final IconData icon;
  final String label;
  final bool selected;
  final ColorScheme scheme;
  final bool isDark;
  final VoidCallback onTap;

  const _PillTabItem({
    required this.icon,
    required this.label,
    required this.selected,
    required this.scheme,
    required this.isDark,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    return Expanded(
      child: InkWell(
        borderRadius: BorderRadius.circular(28),
        onTap: onTap,
        child: AnimatedContainer(
          duration: const Duration(milliseconds: 180),
          decoration: BoxDecoration(
            color: selected
                ? (isDark ? Colors.white.withValues(alpha: 0.12) : Colors.black.withValues(alpha: 0.07))
                : Colors.transparent,
            borderRadius: BorderRadius.circular(28),
          ),
          child: Column(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Icon(icon, size: 22, color: selected ? scheme.primary : scheme.onSurface),
              const SizedBox(height: 2),
              Text(
                label,
                style: TextStyle(
                  fontSize: 11,
                  fontWeight: selected ? FontWeight.w700 : FontWeight.w500,
                  color: selected ? scheme.primary : scheme.onSurface,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _AuditRow extends StatelessWidget {
  final IconData icon;
  final Color color;
  final String label;
  final int count;
  final VoidCallback? onTap;

  const _AuditRow({
    required this.icon,
    required this.color,
    required this.label,
    required this.count,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return ListTile(
      dense: true,
      contentPadding: EdgeInsets.zero,
      leading: Icon(icon, color: count > 0 ? color : Colors.green.shade600, size: 20),
      title: Text(label, style: const TextStyle(fontSize: 14)),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text(
            '$count',
            style: TextStyle(
              fontWeight: FontWeight.w700,
              color: count > 0 ? color : Colors.green.shade700,
            ),
          ),
          if (onTap != null) Icon(Icons.chevron_right_rounded, size: 18, color: scheme.onSurfaceVariant),
        ],
      ),
      onTap: onTap,
    );
  }
}

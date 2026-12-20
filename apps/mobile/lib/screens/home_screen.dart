import 'dart:async';
import 'dart:convert';
import 'dart:math' as math;

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/widgets/vault_icon.dart';
import 'package:mobile/screens/account_totp_page.dart';
import 'package:mobile/screens/add_account_sheet.dart';
import 'package:mobile/screens/backup_setup_page.dart';
import 'package:mobile/screens/item_detail_screen.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/screens/onboarding_steps.dart';
import 'package:mobile/screens/settings_screen.dart';
import 'package:mobile/widgets/activity_labels.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/services/transfer_key.dart';
import 'package:mobile/widgets/transfer_picker.dart';
import 'package:mobile/widgets/transfer_page.dart';
import 'package:mobile/widgets/transfer_status.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:mobile/utils/item_search.dart';
import 'package:mobile/widgets/brand_badge.dart';
import 'package:mobile/widgets/card_network_badge.dart';
import 'package:mobile/widgets/new_item_sheet.dart';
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
  bool _autoClearClipboard = true;
  String? _defaultVaultId;

  bool _showFavorites = true;
  bool _showRecent = true;
  bool _showVaults = true;
  bool _showPinned = true;
  List<PinnedFieldRef> _pinnedFields = [];
  Map<String, VaultCustomMeta> _vaultMeta = {};
  ItemSortMode _sortMode = ItemSortMode.titleAsc;
  Map<String, ItemUsageStats> _itemUsage = {};

  DateTime? _pausedAt;
  Timer? _syncWatchTimer;
  BigInt? _lastSyncRevision;
  bool _syncWatchBusy = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    CredentialExchangeBridge.setHandlers(
      onReady: () async {
        if (!mounted || _locking) return;
        _backupPrompt.deferForTransfer();
        await _drainCredentialExchange();
      },
    );
    unawaited(_openAccount());
  }

  @override
  void dispose() {
    CredentialExchangeBridge.clearHandlers();
    _syncWatchTimer?.cancel();
    WidgetsBinding.instance.removeObserver(this);
    _itemsSearchCtrl.dispose();
    super.dispose();
  }

  MobileAccount? get _activeAccount {
    for (final acc in _accounts) {
      if (acc.active) return acc;
    }
    return _accounts.isNotEmpty ? _accounts.first : null;
  }

  bool _accountTotpPageOpen = false;

  bool _accountVerified = false;
  int _accountGeneration = 0;

  /// Do not load items or publish them to AutoFill while verification is pending.
  Future<bool> _enforceAccountTotp() async {
    if (_accountTotpPageOpen || !mounted || _locking) return false;
    _accountTotpPageOpen = true;
    try {
      if (!await accountTotpReady()) {
        if (!mounted || _locking) return false;
        // A previously configured folder may carry this device's signed factor.
        // Never block a local code prompt on iCloud or enable a backup here.
        if (!_icloudInitialized && _accountGeneration == 0) {
          unawaited(_resumeVerificationSync(_accountGeneration));
        }
        final fresh = _accountGeneration == 0 && await BiometricStore.backupSetupPending();
        if (!mounted || _locking) return false;
        final confirmed = await Navigator.of(context).push<bool>(
          MaterialPageRoute(
            builder: (_) => AccountTotpPage(mandatory: true, freshAccount: fresh),
          ),
        );
        if (!mounted || _locking) return false;
        if (confirmed != true || !await accountTotpReady()) {
          await _lockNow();
          return false;
        }
      }
      if (!mounted || _locking) return false;
      return true;
    } catch (_) {
      await _lockNow();
      return false;
    } finally {
      _accountTotpPageOpen = false;
    }
  }

  bool _locking = false;

  Future<void> _autoUnlockSavedSecondaryAccounts() async {
    try {
      final accounts = await listAccounts();
      if (!mounted || _locking) return;
      final activeBefore = accounts.where((a) => a.active).firstOrNull?.id;
      if (activeBefore == null) return;
      var unlockedAny = false;
      for (final acc in accounts) {
        if (!mounted || _locking) return;
        if (acc.isPrimary || acc.unlocked) continue;
        final saved = await BiometricStore.readAccountSecret(acc.id);
        if (!mounted || _locking) return;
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
      if (!mounted || _locking) return;
      if (unlockedAny) {
        await setActiveAccount(accountId: activeBefore);
        if (!await accountTotpReady()) await _lockNow();
      }
    } catch (_) {
      await _lockNow();
    }
  }

  Future<void> _openAccount() async {
    _lockPolicy = await BiometricStore.readLockPolicy();
    if (!mounted || _locking) return;
    if (!await _enforceAccountTotp() || !mounted || _locking) return;
    await _offerBackupSetup();
    if (!mounted || _locking) return;
    // Opening a secondary temporarily changes the active session in Rust.
    // Restore the verified account before allowing refreshes or imports.
    await _autoUnlockSavedSecondaryAccounts();
    if (!mounted || _locking) return;
    setState(() => _accountVerified = true);
    _startSyncWatch();
    // An import should not wait behind the security audit or cloud sync.
    await _drainCredentialExchange();
    if (mounted && !_locking) await _refreshAll();
  }

  final _backupPrompt = OptionalBackupPrompt();
  bool _credentialExchangeBusy = false;
  bool _credentialExchangeRequested = false;

  bool get _french => WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';

  Future<void> _drainCredentialExchange() async {
    if (!mounted || !_accountVerified || _accountTotpPageOpen || _locking) return;
    if (_credentialExchangeBusy) {
      _credentialExchangeRequested = true;
      return;
    }
    final generation = _accountGeneration;
    bool isCurrent() => mounted && !_locking && _accountVerified &&
        !_accountTotpPageOpen && generation == _accountGeneration;
    _credentialExchangeBusy = true;
    try {
      final err = await CredentialExchangeBridge.consumeLastError();
      if (err != null && err.isNotEmpty && isCurrent()) await _transferError(credentialTransferError(err));
      while (isCurrent()) {
        final payload = await CredentialExchangeBridge.peekPendingPayload();
        if (payload == null || payload.isEmpty) break;
        if (!isCurrent() || !await accountTotpReady() || !isCurrent()) return;
        final List<TransferKey> keys;
        try {
          keys = TransferKey.read(payload);
        } on FormatException {
          await CredentialExchangeBridge.ackPendingPayload();
          if (isCurrent()) {
            await _transferError(_french
                ? 'Transfert incomplet. Les originaux restent dans le gestionnaire source.'
                : 'Incomplete transfer. The originals remain in the source app.');
          }
          continue;
        }
        final source = credentialTransferSource(payload);
        if (source == null) {
          await CredentialExchangeBridge.ackPendingPayload();
          if (isCurrent()) {
            await _transferError(_french
                ? 'Sélectionnez un seul compte source et relancez le transfert.'
                : 'Select one source account and start the transfer again.');
          }
          continue;
        }
        final accounts = await listAccounts();
        final active = accounts.where((account) => account.active).firstOrNull;
        final vaults = (await listVaults()).where((vault) =>
          const {'owner', 'editor', 'admin', 'manager', 'coowner'}.contains(vault.role)).toList();
        if (!mounted || !isCurrent() || active == null || !active.unlocked) return;
        final destination = active.name.trim().isEmpty ? active.email : active.name;
        final preview = await previewCredentialExchange(jsonPayload: payload);
        if (!mounted || !isCurrent()) return;
        final selection = await chooseTransfer(context, keys, destination, vaults, preview: preview, source: source);
        if (!isCurrent()) return;
        if (selection == null) {
          await CredentialExchangeBridge.ackPendingPayload();
          continue;
        }
        final (:key, :target) = selection;
        final current = (await listAccounts()).where((a) => a.active && a.unlocked).firstOrNull;
        if (!isCurrent() || current?.id != active.id || !await accountTotpReady() || !isCurrent()) return;
        final outcome = await _runImport(
          current: isCurrent,
          routes: key == null ? preview.routes.length : 1,
          write: () => importCredentialExchange(
            reviewedRoutes: preview.routes,
            jsonPayload: key == null ? payload : key.selectedPayload(vaultId: target!),
            accountId: active.id,
          ),
          acknowledge: CredentialExchangeBridge.ackPendingPayload,
        );
        if (outcome == null || !isCurrent()) return;
        final (:report, :refreshPending) = outcome;
        await _showTransferReport(report, preview: key == null ? preview : null, refreshPending: refreshPending);
        if (refreshPending) return;
      }
    } catch (error) {
      if (isCurrent()) {
        if (error.toString().contains('TRANSFER_DESTINATIONS_CHANGED')) {
          await _transferError(_text('Vaults changed. Review the destinations again.', 'Les coffres ont changé. Vérifiez à nouveau les destinations.'));
          return;
        }
        final fr = WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
        await _transferError(fr
            ? 'Transfert interrompu. Vérifiez le compte déverrouillé avant de réessayer.'
            : 'Transfer interrupted. Check the unlocked account before retrying.');
      }
    } finally {
      _credentialExchangeBusy = false;
      if (_credentialExchangeRequested) {
        _credentialExchangeRequested = false;
        unawaited(_drainCredentialExchange());
      }
    }
  }

  Future<({T report, bool refreshPending})?> _runImport<T>({
    required bool Function() current,
    required Future<T> Function() write,
    int? routes,
    Future<void> Function()? acknowledge,
  }) async {
    if (!mounted || !current()) return null;
    final navigator = Navigator.of(context);
    final saved = ValueNotifier(false);
    final progress = MaterialPageRoute<void>(
      builder: (_) => ImportProgressPage(routes: routes, saved: saved),
    );
    unawaited(navigator.push(progress));
    try {
      await WidgetsBinding.instance.endOfFrame;
      if (!current()) return null;
      final report = await write();
      saved.value = true;
      try {
        await acknowledge?.call();
        if (!current()) return null;
        await _refreshAll(silent: true);
        return (report: report, refreshPending: false);
      } catch (_) {
        // A refresh failure cannot undo the local write or justify replaying it.
        return (report: report, refreshPending: true);
      }
    } finally {
      if (progress.isActive) navigator.removeRoute(progress);
      unawaited(progress.completed.whenComplete(saved.dispose));
    }
  }

  Future<bool> _syncTransfer() async {
    try {
      return await syncNow() > 0;
    } catch (_) {
      // The local import is already committed. Do not retry the import.
      return false;
    }
  }

  Future<void> _transferError(String message) async {
    if (!mounted || _locking) return;
    await Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (ctx) => TransferPage(
        title: _text('Import', 'Import'),
        caption: _text('Import interrupted', 'Import interrompu'),
        icon: Icons.info_outline,
        action: _text('Close', 'Fermer'),
        onAction: () => Navigator.pop(ctx),
        children: [TransferNote(message)],
      ),
    ));
  }

  Future<void> _showTransferReport(MobileCxfReport report, {MobileTransferPreview? preview, bool refreshPending = false}) async {
    final passwords = report.passwordsAdded;
    final codes = report.totpsAdded;
    final changed = report.itemsUpdated + report.itemsCreated;
    final partial = report.itemsDeferred > BigInt.zero || report.passkeysDeferred > BigInt.zero;
    await _transferResult(
      count: changed,
      caption: partial
          ? _text('Partial import', 'Import partiel')
          : changed == BigInt.zero
              ? _text('No changes', 'Aucune modification')
              : _text('Import complete', 'Import terminé'),
      summary: TransferSummary(report),
      partial: partial,
      changed: changed > BigInt.zero,
      note: refreshPending
          ? _text('Import processed. The list may need to refresh.', 'Import traité. La liste reste à actualiser.')
          : report.passkeysCount == BigInt.zero && !partial
              ? credentialTransferSummary(report, french: _french)
              : null,
      details: [
        if (preview != null)
          TransferRow(Icons.password, _text('Passwords detected', 'Mots de passe détectés'), value: '${preview.passwordsCount}'),
        TransferRow(Icons.password, _text('Passwords added', 'Mots de passe ajoutés'), value: '$passwords'),
        ...passkeyReportRows(report),
        TransferRow(Icons.timer_outlined, _text('Authenticators added', 'Codes 2FA ajoutés'), value: '$codes'),
        if (report.totalItems > changed + report.itemsDeferred)
          TransferRow(Icons.check_circle_outline, _text('Entries unchanged', 'Fiches inchangées'), value: '${report.totalItems - changed - report.itemsDeferred}'),
        TransferRow(Icons.add, _text('Created', 'Créations'), value: '${report.itemsCreated}'),
        TransferRow(Icons.edit_outlined, _text('Updated', 'Mises à jour'), value: '${report.itemsUpdated}'),
        if (report.itemsDeferred > BigInt.zero)
          TransferRow(Icons.info_outline, _text('Entries to review', 'Fiches à vérifier'), value: '${report.itemsDeferred}'),
        if (report.deferredUnassigned > BigInt.zero)
          TransferRow(Icons.info_outline, _text('No destination selected', 'Aucune destination choisie'), value: '${report.deferredUnassigned}'),
        if (report.deferredMissingVault > BigInt.zero)
          TransferRow(Icons.info_outline, _text('Destination unavailable', 'Coffre de destination indisponible'), value: '${report.deferredMissingVault}'),
        if (report.deferredAmbiguousVault > BigInt.zero)
          TransferRow(Icons.info_outline, _text('Multiple possible vaults', 'Plusieurs coffres possibles'), value: '${report.deferredAmbiguousVault}'),
        if (report.deferredReadOnly > BigInt.zero)
          TransferRow(Icons.info_outline, _text('Restricted or read-only vault', 'Coffre restreint ou en lecture seule'), value: '${report.deferredReadOnly}'),
        if (report.deferredUnsupported > BigInt.zero)
          TransferRow(Icons.info_outline, _text('Unsupported entry type', 'Type de fiche non pris en charge'), value: '${report.deferredUnsupported}'),
        if (report.deferredInvalidTotp > BigInt.zero)
          TransferRow(Icons.info_outline, _text('Invalid 2FA setup', 'Configuration 2FA invalide'), value: '${report.deferredInvalidTotp}'),
        if (report.deferredUnmatchedLogin > BigInt.zero)
          TransferRow(Icons.info_outline, _text('No unique editable login', 'Aucune fiche unique modifiable'), value: '${report.deferredUnmatchedLogin}'),
        if (preview != null && preview.collections.isNotEmpty)
          TransferRow(Icons.folder_outlined, _text('Source vaults', 'Coffres source'), value: preview.collections.join(', ')),
      ],
    );
  }

  Future<void> _transferResult({
    required BigInt count,
    required String caption,
    required bool changed,
    required List<Widget> details,
    Widget? summary,
    bool partial = false,
    String? note,
  }) async {
    final generation = _accountGeneration;
    bool current() => mounted && !_locking && _accountVerified && generation == _accountGeneration;
    if (!current()) return;
    final sync = changed ? _syncTransfer() : null;
    final canConfigure = !_icloudAutoBackup && _activeAccount?.isPrimary == true;
    await Navigator.of(context).push(MaterialPageRoute<void>(
      builder: (ctx) => TransferResultPage(
        count: count, caption: caption, details: details, note: note, sync: sync,
        summary: summary, partial: partial,
        onBackup: !canConfigure ? null : () async {
          if (!current()) return null;
          String? saved;
          final available = ICloudBackupBridge.getContainerPath().then((path) => path != null);
          await Navigator.of(ctx).push(MaterialPageRoute<void>(
            builder: (_) => BackupSetupPage(
              icloudAvailable: available,
              choose: (choice) async {
                if (!current() || !await _chooseBackup(choice, inline: true)) return false;
                if (choice == BackupChoice.files) saved = _text('Encrypted copy saved', 'Copie chiffrée enregistrée');
                if (choice == BackupChoice.icloud) saved = _text('iCloud Drive enabled', 'iCloud Drive activé');
                return true;
              },
            ),
          ));
          return saved;
        },
      ),
    ));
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

  Future<void> _resumeVerificationSync(int generation) async {
    bool pending() => mounted && !_locking && !_accountVerified && generation == _accountGeneration;
    try {
      if (await BiometricStore.readIcloudAutoBackup() != true || !pending()) return;
      final path = await ICloudBackupBridge.getContainerPath();
      if (path == null || !pending() || await getSyncFolder() == path || !pending()) return;
      await configureAccountBackup(accountId: 'primary', path: path, snapshot: false);
    } catch (err) {
      if (pending()) _snack(deviceUnlockError(err));
    }
  }

  String _text(String english, String french) =>
      WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr' ? french : english;

  Future<void> _offerBackupSetup() async {
    try {
      // Only local account creation sets pending. No preference is a normal
      // state for paired, restored and pre-existing vaults.
      if (!await BiometricStore.backupSetupPending() || !mounted || _locking) return;
      final accounts = await listAccounts();
      if (!mounted || _locking || !accounts.any((a) => a.active && a.isPrimary)) return;
      final account = await accountTotpContext();
      if (!mounted || _locking) return;
      if (account.otherDevices != 0) {
        await BiometricStore.finishPendingBackupSetup();
        return;
      }
      final status = await currentStatus();
      if (!mounted || _locking) return;
      var saved = false;
      if (status.hasRecoveryCode) {
        final confirmed = await Navigator.of(context).push<bool>(
          MaterialPageRoute(builder: (_) => const ResumeRecoveryPage()),
        );
        if (confirmed == null || !mounted || _locking) return;
        saved = confirmed;
      }
      if (!saved && !await _showRecoveryPage()) return;
      if (!mounted || _locking) return;
      // Leaving the optional destination page is equivalent to choosing later.
      // Do not ask for recovery confirmation again after a normal unlock.
      await BiometricStore.finishPendingBackupSetup();
      if (!mounted || _locking) return;
      await _backupPrompt.show(
        context,
        hasTransfer: CredentialExchangeBridge.hasIncomingTransfer,
        icloudAvailable: () async => await ICloudBackupBridge.getContainerPath() != null,
        choose: _chooseBackup,
      );
    } catch (err) {
      if (mounted && !_locking) _snack(deviceUnlockError(err));
    }
  }

  Future<bool> _chooseBackup(BackupChoice choice, {bool inline = false}) async {
    if (!mounted || _locking) return false;
    if (choice == BackupChoice.icloud) return _toggleIcloudAutoBackup(true, inline: inline);
    if (choice == BackupChoice.files) {
      final bytes = await exportAutoBackupBytes();
      if (!mounted || _locking) return false;
      final saved = await FilePicker.saveFile(
        fileName: 'localvault-${DateTime.now().millisecondsSinceEpoch}.lvbk',
        bytes: bytes,
      );
      if (saved == null || !mounted || _locking) return false;
      if (!inline) _snack(_text('Encrypted backup saved.', 'Sauvegarde chiffrée enregistrée.'));
    }
    return true;
  }

  Future<String?> _syncIcloudAutoBackupState(String accountId) async {
    final generation = _accountGeneration;
    final root = await ICloudBackupBridge.getContainerPath();
    if (root == null || !mounted || _locking || generation != _accountGeneration) return null;
    final path = ICloudBackupBridge.accountPath(root, accountId);
    if (!_icloudInitialized) {
      _icloudInitialized = true;
      final savedPref = await BiometricStore.readIcloudAutoBackup(accountId: accountId);
      if (savedPref == true && generation == _accountGeneration && !_locking) {
        try {
          if (await getSyncFolder() != path || !await getAutoBackupEnabled()) {
            await configureAccountBackup(accountId: accountId, path: path, snapshot: false);
          }
        } catch (err) {
          _icloudInitialized = false;
          if (mounted && !_locking) _snack(deviceUnlockError(err));
        }
      }
    }
    return path;
  }

  Future<bool> _toggleIcloudAutoBackup(bool enable, {bool inline = false}) async {
    if (_icloudBusy) return _icloudAutoBackup;
    final accountId = _activeAccount?.id ?? 'primary';
    final generation = _accountGeneration;
    setState(() => _icloudBusy = true);
    try {
      final root = enable ? await ICloudBackupBridge.getContainerPath() : null;
      if (enable && root == null) {
        final message = _text('Enable iCloud Drive in iOS Settings.', 'Activez iCloud Drive dans les réglages iOS.');
        if (inline) throw message;
        _snack(message);
        return false;
      }
      final path = root == null ? '' : ICloudBackupBridge.accountPath(root, accountId);
      final previous = await getSyncFolder();
      if (!mounted || _locking || generation != _accountGeneration) return false;
      await configureAccountBackup(accountId: accountId, path: path, snapshot: enable);
      try {
        await BiometricStore.saveIcloudAutoBackup(enable, accountId: accountId);
      } catch (_) {
        await configureAccountBackup(accountId: accountId, path: previous, snapshot: false);
        rethrow;
      }
      if (!mounted || _locking || generation != _accountGeneration) return false;
      setState(() => _icloudAutoBackup = enable);
      if (!inline) {
        _snack(enable
            ? _text('Automatic iCloud Drive backups enabled.', 'Sauvegarde automatique iCloud Drive activée.')
            : _text('Automatic iCloud Drive backups disabled.', 'Sauvegarde automatique iCloud Drive désactivée.'));
      }
      await _refreshAll(silent: true);
    } catch (err) {
      if (inline) rethrow;
      if (mounted && !_locking) _snack(deviceUnlockError(err));
    } finally {
      if (mounted) setState(() => _icloudBusy = false);
    }
    return _icloudAutoBackup;
  }

  Future<bool> _refreshAutofillState() async {
    final supported = await AutofillBridge.isSupported();
    final enabled = supported ? await AutofillBridge.isEnabled() : false;
    if (!mounted) return enabled;
    setState(() {
      _autofillSupported = supported;
      _autofillEnabled = enabled;
    });
    return enabled;
  }

  Future<void> _refreshAll({bool silent = false}) async {
    final generation = _accountGeneration;
    bool isCurrent() => mounted && !_locking && _accountVerified && generation == _accountGeneration;
    if (!isCurrent()) return;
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
      final pinnedFields = await BiometricStore.readPinnedFields();
      final vaultMeta = await BiometricStore.readVaultMetaMap();
      final sortMode = await BiometricStore.readItemSortMode();
      final itemUsage = await BiometricStore.readItemUsageMap();
      final rev = await syncRevision();
      if (!isCurrent()) return;
      _lastSyncRevision = rev;

      final activeAcc = accounts.where((a) => a.active).firstOrNull ??
          (accounts.isNotEmpty ? accounts.first : null);
      if (activeAcc != null) {
        unawaited(
          BiometricStore.saveLastAccountDisplay(
            name: activeAcc.name,
            email: activeAcc.email,
            color: activeAcc.color,
          ),
        );
      }

      setState(() {
        _accounts = accounts;
        _vaults = vaults;
        _allItems = allItems;
        _filteredItems = sectionItems;
        _hasRecovery = status.hasRecoveryCode;
        _showWebsiteIcons = showWebsiteIcons;
        _pinnedFields = pinnedFields;
        _vaultMeta = vaultMeta;
        _sortMode = sortMode;
        _itemUsage = itemUsage;
        _loading = false;
      });

      unawaited(AutofillBridge.syncFromVault(isCurrent: isCurrent));

      // Phase 2: security score and device preferences. Peer and backup lists load in Settings.
      final audit = await securityAudit();
      final hibpEnabled = await BiometricStore.readHibpEnabled();
      final autoClearClipboard = await BiometricStore.readAutoClearClipboard();
      final defaultVaultId = await BiometricStore.readDefaultVaultId();
      final policy = await BiometricStore.readLockPolicy();
      final bioSupported = await BiometricStore.canUseBiometrics();
      final bioLabel = bioSupported ? await BiometricStore.biometricLabel() : 'Face ID';
      final bioPref = await BiometricStore.readBiometricPreference();
      final bioEnabled =
          bioSupported && bioPref != false && await BiometricStore.hasSavedSecret();
      final supported = await AutofillBridge.isSupported();
      final enabled = supported ? await AutofillBridge.isEnabled() : false;
      if (!isCurrent()) return;
      final icloudPath = activeAcc == null ? null : await _syncIcloudAutoBackupState(activeAcc.id);
      final autoBackupEnabled = await getAutoBackupEnabled() && await getSyncFolder() == icloudPath;

      if (!isCurrent()) return;
      setState(() {
        _icloudBackupPath = icloudPath;
        _icloudAutoBackup = autoBackupEnabled && icloudPath != null;
        _audit = audit;
        _hibpEnabled = hibpEnabled;
        _autoClearClipboard = autoClearClipboard;
        _defaultVaultId = defaultVaultId;
        _lockPolicy = policy;
        _biometricSupported = bioSupported;
        _biometricLabel = bioLabel;
        _biometricEnabled = bioEnabled;
        _autofillSupported = supported;
        _autofillEnabled = enabled;
      });
    } catch (err) {
      if (isCurrent()) {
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

  Future<void> _lockNow({bool clearAutofill = false}) async {
    if (!mounted || _locking) return;
    _locking = true;
    if (clearAutofill) {
      await AutofillBridge.clearIndex();
    }
    try {
      await lockVault();
    } catch (_) {}
    if (mounted) widget.onLocked();
  }

  Future<bool> _toggleBiometricUnlock(bool enable) async {
    if (!enable) {
      await BiometricStore.clearSecret(disablePreference: true);
      if (mounted) {
        setState(() => _biometricEnabled = false);
        _snack('Déverrouillage par $_biometricLabel désactivé.');
      }
      return false;
    }

    if (await BiometricStore.hasSavedSecret()) {
      await BiometricStore.saveBiometricPreference(true);
      if (mounted) {
        setState(() => _biometricEnabled = true);
        _snack('Déverrouillage par $_biometricLabel activé.');
      }
      return true;
    }
    if (!mounted) return false;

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
                'Saisissez une dernière fois votre mot de passe pour autoriser le déverrouillage rapide par $_biometricLabel.',
              ),
              const SizedBox(height: 12),
              TextField(
                controller: passCtrl,
                obscureText: true,
                autofocus: true,
                decoration: const InputDecoration(
                  labelText: 'Mot de passe',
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
                        setDialogState(() => dialogError = 'Entrez votre mot de passe.');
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
                          dialogError = 'Mot de passe incorrect.';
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
      return true;
    }
    return _biometricEnabled;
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

  Future<void> _openWatchtowerSheet({bool openJournal = false}) async {
    await showModalBottomSheet<void>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (_) => WatchtowerSheet(
        openJournal: openJournal,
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

  Future<void> _openSettings() async {
    await Navigator.of(context).push(
      MaterialPageRoute(
        fullscreenDialog: true,
        builder: (_) => SettingsScreen(
          onOpenJournal: () => _openWatchtowerSheet(openJournal: true),
          accounts: _accounts,
          activeAccount: _activeAccount,
          vaults: _vaults,
          defaultVaultId: _defaultVaultId,
          onDefaultVaultChanged: (vaultId) async {
            if (mounted) setState(() => _defaultVaultId = vaultId);
            await BiometricStore.saveDefaultVaultId(vaultId);
          },
          onCreateVault: _showCreateVaultDialog,
          onManageAccounts: _showVaultSwitcher,
          biometricLabel: _biometricLabel,
          biometricSupported: _biometricSupported,
          biometricEnabled: _biometricEnabled,
          onToggleBiometric: _toggleBiometricUnlock,
          lockPolicy: _lockPolicy,
          onLockPolicyChanged: (policy) {
            if (mounted) setState(() => _lockPolicy = policy);
          },
          hasRecovery: _hasRecovery,
          onCreateRecovery: _showRecoveryPage,
          autoClearClipboard: _autoClearClipboard,
          onAutoClearClipboardChanged: (enabled) async {
            if (mounted) setState(() => _autoClearClipboard = enabled);
            await BiometricStore.saveAutoClearClipboard(enabled);
          },
          onLock: () => _lockNow(clearAutofill: true),
          onLockAndSuspendBiometrics: () async {
            await BiometricStore.clearSecret(disablePreference: false);
            await _lockNow(clearAutofill: true);
          },
          autofillSupported: _autofillSupported,
          autofillEnabled: _autofillEnabled,
          onAutofillClosed: _refreshAutofillState,
          showWebsiteIcons: _showWebsiteIcons,
          onShowWebsiteIcons: (value) async {
            if (mounted) setState(() => _showWebsiteIcons = value);
            try {
              await BiometricStore.saveShowWebsiteIcons(value);
            } catch (_) {}
          },
          hibpEnabled: _hibpEnabled,
          onHibpChanged: (value) async {
            await BiometricStore.saveHibpEnabled(value);
            if (mounted) setState(() => _hibpEnabled = value);
          },
          tfaDomainCount: _audit?.tfaDomainCount ?? 1654,
          icloudAutoBackup: _icloudAutoBackup,
          icloudAvailable: _icloudBackupPath != null,
          onToggleIcloud: _toggleIcloudAutoBackup,
          onAddGuardian: _showAddGuardianDialog,
          onShowGuardianRestoreQr: _showGuardianRestoreQr,
          onImport1Pux: _import1Pux,
          onImportCxf: _importPasskeysCxf,
        ),
      ),
    );
    if (mounted) await _refreshAll(silent: true);
  }

  Future<void> _openItem(String itemId) async {
    unawaited(BiometricStore.recordItemUse(itemId));
    final prevUsage = _itemUsage[itemId];
    _itemUsage = Map<String, ItemUsageStats>.from(_itemUsage)
      ..[itemId] = ItemUsageStats(
        count: (prevUsage?.count ?? 0) + 1,
        lastUsedMs: DateTime.now().millisecondsSinceEpoch,
      );
    final changed = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemDetailScreen(
          itemId: itemId,
          vaults: _vaults,
          showWebsiteIcons: _showWebsiteIcons,
          activeAccount: _activeAccount,
          vaultMeta: _vaultMeta,
        ),
      ),
    );
    if (changed == true) {
      await _refreshAll();
    } else {
      try {
        final fresh = await securityAudit();
        final pinned = await BiometricStore.readPinnedFields();
        if (mounted) {
          setState(() {
            _audit = fresh;
            _pinnedFields = pinned;
          });
        }
      } catch (_) {}
    }
  }

  Future<void> _createNewItem() async {
    if (_vaults.isEmpty) return;
    final selection = await showNewItemSheet(
      context,
      onImport1Pux: _import1Pux,
      onImportCxf: _importPasskeysCxf,
    );
    if (selection == null || !mounted) return;
    final defaultValid = _defaultVaultId != null && _vaults.any((v) => v.id == _defaultVaultId)
        ? _defaultVaultId
        : null;
    final targetVault = _selectedVaultId ?? defaultValid ?? _vaults.first.id;
    final saved = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemEditorScreen(
          initialVaultId: targetVault,
          vaults: _vaults,
          initialTemplate: selection.template,
          prefilledTitle: selection.prefilledTitle,
          prefilledUrl: selection.prefilledUrl,
          activeAccount: _activeAccount,
          vaultMeta: _vaultMeta,
        ),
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

  Future<void> _openAddAccountSheet() async {
    if (!_accountVerified || _locking) return;
    _suspendAccount();
    final added = await showModalBottomSheet<MobileAccount>(
      context: context,
      isScrollControlled: true,
      enableDrag: false,
      showDragHandle: false,
      builder: (_) => AddAccountSheet(
        biometricLabel: _biometricLabel,
      ),
    );
    if (added == null) {
      await _resumePreviousAccount();
      return;
    }
    if (await _loadChangedAccount() && mounted) {
      _snack('Compte « ${added.name} » ouvert.');
    }
  }

  Future<void> _editAccountProfileDialog(MobileAccount account) async {
    final nameCtrl = TextEditingController(text: account.name);
    final emailCtrl = TextEditingController(text: account.email);
    var selectedColor = account.color;
    final saved = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setLocal) {
          final scheme = Theme.of(ctx).colorScheme;
          return AlertDialog(
            title: const Text('Modifier le compte'),
            content: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  TextField(
                    controller: nameCtrl,
                    textCapitalization: TextCapitalization.words,
                    decoration: const InputDecoration(
                      labelText: 'Nom complet',
                      hintText: 'Prénom Nom',
                    ),
                  ),
                  const SizedBox(height: 12),
                  TextField(
                    controller: emailCtrl,
                    keyboardType: TextInputType.emailAddress,
                    autocorrect: false,
                    decoration: const InputDecoration(
                      labelText: 'Adresse e-mail',
                      hintText: 'prenom@exemple.fr',
                    ),
                  ),
                  const SizedBox(height: 14),
                  Row(
                    children: [
                      for (final c in kAccountColors)
                        Padding(
                          padding: const EdgeInsets.only(right: 8),
                          child: GestureDetector(
                            onTap: () => setLocal(() => selectedColor = c.id),
                            child: Container(
                              width: 26,
                              height: 26,
                              decoration: BoxDecoration(
                                color: c.color,
                                shape: BoxShape.circle,
                                border: selectedColor == c.id
                                    ? Border.all(color: scheme.onSurface, width: 2.5)
                                    : null,
                              ),
                              child: selectedColor == c.id
                                  ? const Icon(Icons.check_rounded, size: 15, color: Colors.white)
                                  : null,
                            ),
                          ),
                        ),
                    ],
                  ),
                ],
              ),
            ),
            actions: [
              TextButton(
                onPressed: () => Navigator.of(ctx).pop(false),
                child: const Text('Annuler'),
              ),
              FilledButton(
                onPressed: () => Navigator.of(ctx).pop(true),
                child: const Text('Enregistrer'),
              ),
            ],
          );
        },
      ),
    );
    final nextName = nameCtrl.text.trim();
    final nextEmail = emailCtrl.text.trim();
    nameCtrl.dispose();
    emailCtrl.dispose();
    if (saved != true || nextName.isEmpty) return;
    try {
      await renameAccount(
        accountId: account.id,
        name: nextName,
        email: nextEmail,
        color: selectedColor,
      );
      await _refreshAll(silent: true);
      _snack('Compte « $nextName » mis à jour.');
    } catch (err) {
      _snack('Mise à jour impossible : $err');
    }
  }

  void _suspendAccount() {
    setState(() {
      _accountGeneration++;
      _icloudInitialized = false;
      _icloudAutoBackup = false;
      _icloudBackupPath = null;
      _accountVerified = false;
    });
  }

  Future<void> _resumePreviousAccount() async {
    if (!mounted || _locking) return;
    final generation = _accountGeneration;
    final previous = _activeAccount;
    if (previous == null) {
      await _lockNow();
      return;
    }
    try {
      await setActiveAccount(accountId: previous.id);
      if (!await accountTotpReady()) {
        await _lockNow();
        return;
      }
      if (!mounted || _locking || generation != _accountGeneration) return;
      setState(() => _accountVerified = true);
      await _drainCredentialExchange();
    } catch (_) {
      await _lockNow();
    }
  }

  Future<bool> _loadChangedAccount() async {
    if (!mounted || _locking) return false;
    final generation = ++_accountGeneration;
    setState(() {
      _accountVerified = false;
      _resetFiltersAndSearch();
      _accounts = [];
      _vaults = [];
      _allItems = [];
      _filteredItems = [];
      _audit = null;
    });
    if (!await _enforceAccountTotp() || !mounted || _locking || generation != _accountGeneration) {
      return false;
    }
    setState(() => _accountVerified = true);
    await _drainCredentialExchange();
    if (!mounted || _locking || generation != _accountGeneration) return false;
    await _refreshAll();
    return mounted && !_locking && generation == _accountGeneration;
  }

  Future<void> _switchToAccount(MobileAccount account) async {
    if (!_accountVerified || _locking) return;
    _suspendAccount();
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
          if (!mounted || _locking) return;
          final ok = await _promptUnlockAccount(account);
          if (!ok) {
            await _resumePreviousAccount();
            return;
          }
        }
      }
      if (await _loadChangedAccount() && mounted) {
        _snack('Compte « ${account.name} » actif.');
      }
    } catch (err) {
      await _resumePreviousAccount();
      if (mounted && !_locking) _snack('Impossible d\'ouvrir ce compte : $err');
    }
  }

  Future<bool> _promptUnlockAccount(MobileAccount account) async {
    var password = '';
    var remember = true;
    String? errMsg;
    var busy = false;
    final unlocked = await showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setLocal) => PopScope(
          canPop: !busy,
          child: AlertDialog(
            title: Text('Déverrouiller ${account.name}'),
            content: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                TextField(
                  onChanged: (value) => password = value,
                  autofocus: true,
                  obscureText: true,
                  decoration: const InputDecoration(
                    labelText: 'Mot de passe',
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
                        final pw = password;
                        if (pw.isEmpty) return;
                        setLocal(() {
                          busy = true;
                          errMsg = null;
                        });
                        try {
                          await withNewDeviceCode(
                            ctx,
                            (totpCode) => unlockSecondaryAccount(
                              accountId: account.id,
                              password: pw,
                              deviceName: BiometricStore.deviceDisplayName(),
                              totpCode: totpCode,
                            ),
                          );
                          if (remember) {
                            try {
                              await BiometricStore.saveAccountSecret(account.id, pw);
                            } catch (_) {}
                          }
                          if (ctx.mounted) Navigator.of(ctx).pop(true);
                        } catch (err) {
                          if (!ctx.mounted) return;
                          setLocal(() {
                            busy = false;
                            errMsg = deviceUnlockError(err);
                          });
                        }
                      },
                child: const Text('Déverrouiller'),
              ),
            ],
          ),
        ),
      ),
    );
    return unlocked == true;
  }

  Future<void> _confirmRemoveSecondaryAccount(MobileAccount account) async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text('Retirer « ${account.name} » ?'),
        content: const Text(
          'Ce compte sera déconnecté de cet appareil et son mot de passe mémorisé sera effacé. '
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
      if (await _loadChangedAccount() && mounted) {
        _snack('Compte « ${account.name} » retiré.');
      }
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
                        ? (acc.email.isNotEmpty
                            ? '${acc.email}\n${acc.vaultCount} coffre(s) · ${acc.itemCount} élément(s)'
                            : '${acc.vaultCount} coffre(s) · ${acc.itemCount} élément(s)')
                        : (acc.email.isNotEmpty
                            ? '${acc.email}\nVerrouillé · toucher pour déverrouiller'
                            : 'Verrouillé · toucher pour déverrouiller'),
                  ),
                  isThreeLine: acc.email.isNotEmpty,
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
                      PopupMenuButton<String>(
                        tooltip: 'Options du compte',
                        onSelected: (action) async {
                          Navigator.of(ctx).pop();
                          if (action == 'edit') {
                            await _editAccountProfileDialog(acc);
                          } else if (action == 'lock') {
                            await lockSecondaryAccount(accountId: acc.id);
                            if (await _loadChangedAccount() && mounted) {
                              _snack('Compte « ${acc.name} » verrouillé.');
                            }
                          } else if (action == 'remove') {
                            await _confirmRemoveSecondaryAccount(acc);
                          }
                        },
                        itemBuilder: (_) => [
                          const PopupMenuItem(
                            value: 'edit',
                            child: Text('Modifier le profil'),
                          ),
                          if (!acc.isPrimary && acc.unlocked)
                            const PopupMenuItem(
                              value: 'lock',
                              child: Text('Verrouiller'),
                            ),
                          if (!acc.isPrimary)
                            const PopupMenuItem(
                              value: 'remove',
                              child: Text('Retirer de cet appareil'),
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
              const SizedBox(height: 6),
              FilledButton.tonalIcon(
                onPressed: () {
                  Navigator.of(ctx).pop();
                  _openAddAccountSheet();
                },
                icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                label: const Text('Se connecter'),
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
                Builder(
                  builder: (_) {
                    final meta = _vaultMeta[v.id];
                    final desc = meta?.description ?? '';
                    return ListTile(
                      contentPadding: const EdgeInsets.symmetric(horizontal: 6),
                      leading: VaultIcon(v.iconSlug, size: 34),
                      title: Text(v.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                      subtitle: Text(
                        desc.isNotEmpty
                            ? '$desc · ${v.itemCount} élément(s)'
                            : '${v.itemCount} élément(s)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      trailing: _selectedVaultId == v.id
                          ? Icon(Icons.check_rounded, color: scheme.primary)
                          : null,
                      onTap: () {
                        Navigator.of(ctx).pop();
                        setState(() => _selectedVaultId = v.id);
                        _refreshAll();
                      },
                    );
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
    final draft = await showDialog<_NewVaultDraft>(
      context: context,
      builder: (_) => const _CreateVaultDialog(),
    );
    if (draft == null) return;
    try {
      final createdId = await createVault(name: draft.name);
      if (draft.iconKey.isNotEmpty) {
        await setVaultIcon(vaultId: createdId, slug: draft.iconKey);
      }
      await BiometricStore.saveVaultMeta(
        createdId,
        VaultCustomMeta(iconKey: draft.iconKey, description: draft.description),
      );
      _snack('Coffre « ${draft.name} » créé.');
      await _refreshAll();
    } catch (err) {
      _snack(vaultIconError(err));
      if (mounted) await _refreshAll(silent: true);
    }
  }

  Future<void> _import1Pux() async {
    final accountId = _accounts.where((a) => a.active && a.unlocked).firstOrNull?.id;
    if (accountId == null) {
      await _transferError(_text('Unlock the account first.', 'Déverrouillez d’abord le compte.'));
      return;
    }
    final generation = _accountGeneration;
    bool current() => mounted && !_locking && _accountVerified && generation == _accountGeneration;
    final picked = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['1pux'],
    );
    final filePath = picked.firstOrNull?.path;
    if (filePath == null || !current()) return;
    try {
      final preview = await preview1Pux(path: filePath);
      if (!mounted || !current()) return;
      final confirm = await Navigator.of(context).push(MaterialPageRoute<bool>(
        builder: (ctx) => TransferPage(
          title: _text('From 1Password', 'Depuis 1Password'),
          count: preview.passwordsCount > BigInt.zero ? preview.passwordsCount : preview.totalItems,
          caption: preview.passwordsCount > BigInt.zero
              ? passwordCount(preview.passwordsCount, added: false)
              : transferEntries(preview.totalItems, added: false),
          onCancel: () => Navigator.pop(ctx, false),
          action: _text('Import all', 'Tout importer'),
          onAction: () => Navigator.pop(ctx, true),
          children: [
            TransferGroup([
              TransferRow(Icons.folder_outlined, _text('Source vaults', 'Coffres source'),
                value: preview.vaults.map((v) => v.name).join(', ')),
              if (preview.totalArchived > BigInt.zero)
                TransferRow(Icons.archive_outlined, _text('Archived', 'Archives'), value: '${preview.totalArchived}'),
              if (preview.attachmentsSkipped.isNotEmpty)
                TransferRow(Icons.attachment, _text('Attachments excluded', 'Pièces jointes exclues'), value: '${preview.attachmentsSkipped.length}'),
            ]),
            TransferNote(_text('Transfer passkeys separately from 1Password on this iPhone.',
              'Transférez les clés d’accès séparément depuis 1Password sur cet iPhone.')),
          ],
        ),
      ));
      if (confirm != true || !current()) return;
      final outcome = await _runImport(
        current: current,
        routes: preview.vaults.length,
        write: () => import1Pux(accountId: accountId, path: filePath, preserveVaults: true),
      );
      if (outcome == null || !current()) return;
      final report = outcome.report;
      final changed = report.imported + report.itemsUpdated;
      final review = report.itemsAmbiguous + report.itemsConflicting;
      final partial = review > BigInt.zero || report.attachmentsSkipped.isNotEmpty;
      await _transferResult(
        count: changed,
        changed: changed > BigInt.zero,
        partial: partial,
        caption: partial
            ? _text('Partial import', 'Import partiel')
            : changed == BigInt.zero
                ? _text('No changes', 'Aucune modification')
                : _text('Import complete', 'Import terminé'),
        summary: TransferGroup([
          TransferRow(Icons.add, _text('Entries created', 'Fiches créées'), value: '${report.imported}'),
          TransferRow(Icons.edit_outlined, _text('Entries updated', 'Fiches mises à jour'), value: '${report.itemsUpdated}'),
          TransferRow(Icons.info_outline, _text('Entries to review', 'Fiches à vérifier'), value: '$review'),
          if (report.attachmentsSkipped.isNotEmpty)
            TransferRow(Icons.attachment, _text('Attachments skipped', 'Pièces jointes ignorées'), value: '${report.attachmentsSkipped.length}'),
        ]),
        note: outcome.refreshPending ? _text('Refresh pending.', 'Actualisation en attente.') : null,
        details: [
          TransferRow(Icons.password, _text('Passwords detected', 'Mots de passe détectés'), value: '${preview.passwordsCount}'),
          TransferRow(Icons.password, _text('Passwords added', 'Mots de passe ajoutés'), value: '${report.passwordsAdded}'),
          TransferRow(Icons.info_outline, _text('Ambiguous matches', 'Correspondances ambiguës'), value: '${report.itemsAmbiguous}'),
          TransferRow(Icons.info_outline, _text('Conflicts', 'Conflits'), value: '${report.itemsConflicting}'),
          TransferRow(Icons.add, _text('Created', 'Créations'), value: '${report.imported}'),
          TransferRow(Icons.edit_outlined, _text('Updated', 'Mises à jour'), value: '${report.itemsUpdated}'),
          TransferRow(Icons.info_outline, _text('Skipped', 'Fiches ignorées'), value: '${report.itemsSkipped}'),
          TransferRow(Icons.archive_outlined, _text('Archived', 'Archives'), value: '${report.archived}'),
          TransferRow(Icons.delete_outline, _text('Deleted entries skipped', 'Fiches supprimées ignorées'), value: '${report.skippedTrashed}'),
          TransferRow(Icons.attachment, _text('Attachments skipped', 'Pièces jointes ignorées'), value: '${report.attachmentsSkipped.length}'),
        ],
      );
    } catch (_) {
      if (current()) await _transferError(_text('Check your 1Password file and destination vaults.', 'Vérifiez le fichier 1Password et les coffres de destination.'));
    }
  }

  Future<void> _importPasskeysCxf() async {
    final accountId = _accounts.where((a) => a.active && a.unlocked).firstOrNull?.id;
    if (accountId == null) {
      await _transferError(_text('Unlock the account first.', 'Déverrouillez d’abord le compte.'));
      return;
    }
    final generation = _accountGeneration;
    bool current() => mounted && !_locking && _accountVerified && generation == _accountGeneration;
    final importFile = await Navigator.of(context).push(MaterialPageRoute<bool>(
      builder: (ctx) => TransferPage(
        title: _text('Import', 'Import'),
        caption: _text('Transfer passkeys', 'Transférer des clés d’accès'),
        onCancel: () => Navigator.pop(ctx, false),
        action: _text('Choose a CXF file', 'Choisir un fichier CXF'),
        onAction: () => Navigator.pop(ctx, true),
        children: [
          TransferNote(_text(
            'On iOS 26 or later, open 1Password and go to Settings > Advanced > Start Export. Choose LocalVault.',
            'Sur iOS 26 ou plus récent, ouvrez 1Password, puis Réglages > Avancé > Démarrer l’exportation. Choisissez LocalVault.')),
        ],
      ),
    ));
    if (importFile != true || !current()) return;
    final picked = await FilePicker.pickFiles(
      type: FileType.custom,
      allowedExtensions: ['cxf', 'json'],
    );
    final filePath = picked.firstOrNull?.path;
    if (filePath == null || !current()) return;
    try {
      final outcome = await _runImport(
        current: current,
        write: () => importCxfFile(accountId: accountId, path: filePath),
      );
      if (outcome == null || !current()) return;
      await _showTransferReport(outcome.report, refreshPending: outcome.refreshPending);
    } catch (_) {
      if (current()) await _transferError(_text('Check your CXF file and destination vaults.', 'Vérifiez le fichier CXF et les coffres de destination.'));
    }
  }

  Future<bool> _showRecoveryPage() async {
    try {
      final code = await createRecoveryCode();
      if (!mounted || _locking) return false;
      setState(() => _hasRecovery = true);
      final saved = await Navigator.of(context).push<bool>(
        MaterialPageRoute(builder: (_) => RecoveryCodePage(code: code)),
      );
      return saved == true;
    } catch (err) {
      if (mounted && !_locking) _snack(deviceUnlockError(err));
      return false;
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
            child: FittedBox(
              fit: BoxFit.scaleDown,
              child: Text(
                title,
                textAlign: TextAlign.center,
                style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
              ),
            ),
          ),
          _CircleHeaderButton(
            icon: Icons.settings_outlined,
            tooltip: 'Réglages',
            isDark: isDark,
            onTap: _openSettings,
          ),
          const SizedBox(width: 6),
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
          const SizedBox(width: 6),
          _CircleHeaderButton(
            icon: Icons.lock_outline_rounded,
            tooltip: 'Verrouiller',
            isDark: isDark,
            onTap: () => _lockNow(clearAutofill: true),
          ),
          const SizedBox(width: 6),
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
                CardNetworkBadge(
                  network: item.kind == 'card' ? item.cardNetwork : '',
                  size: 40,
                  borderRadius: 11,
                  fallback: ItemBrandBadge(
                    kind: item.kind,
                    title: item.title,
                    urls: item.urls,
                    showWebsiteIcons: _showWebsiteIcons,
                    size: 40,
                    borderRadius: 11,
                  ),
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
                    item.subtitle.isNotEmpty ? item.subtitle : cat.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                  ),
                ],
              ),
            ),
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

  Future<void> _copyPinnedField(PinnedFieldRef ref, String itemTitle) async {
    try {
      final detail = await getItem(itemId: ref.itemId);
      String value = '';
      if (ref.fieldKey == 'username') {
        value = detail.username;
      } else if (ref.fieldKey == 'password') {
        value = detail.password;
      } else if (ref.fieldKey.startsWith('url:')) {
        final idx = int.tryParse(ref.fieldKey.substring(4)) ?? 0;
        if (idx >= 0 && idx < detail.urls.length) value = detail.urls[idx];
      } else if (ref.fieldKey.startsWith('custom:') || ref.fieldKey.startsWith('custom-slot:')) {
        final index = PinnedFieldRef.customKeys(detail.customFields).indexOf(ref.fieldKey);
        if (index >= 0) value = detail.customFields[index].value;
      }
      if (value.isEmpty) {
        _snack('Champ vide ou introuvable dans « $itemTitle ».');
        return;
      }
      await BiometricStore.copySecretWithAutoClear(value);
      try {
        await recordFieldUsage(accountId: detail.sourceAccountId, itemId: detail.id,
            vaultId: detail.vaultId, copied: true);
      } catch (_) {
        if (mounted) _snack(activityText('Local activity unavailable.'));
        return;
      }
      if (!mounted) return;
      HapticFeedback.lightImpact();
      _snack('${ref.fieldLabel} ($itemTitle) copié.');
    } catch (err) {
      _snack('Impossible de copier ce champ : $err');
    }
  }

  Future<void> _unpinField(PinnedFieldRef ref) async {
    await BiometricStore.removePinnedField(ref.itemId, ref.fieldKey);
    final fresh = await BiometricStore.readPinnedFields();
    if (mounted) setState(() => _pinnedFields = fresh);
  }

  Widget _buildHomeTab() {
    final scheme = Theme.of(context).colorScheme;
    final favorites = _allItems.where((i) => i.favorite).toList();
    final recent = [..._allItems]..sort((a, b) => b.updatedMs.compareTo(a.updatedMs));
    final recentTop = recent.take(6).toList();
    final itemById = {for (final it in _allItems) it.id: it};
    final activePinned = _pinnedFields.where((p) => itemById.containsKey(p.itemId)).toList();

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

          // Pinned quick-copy fields (only shown when the user has pinned >=1 field)
          if (activePinned.isNotEmpty) ...[
            _CollapsibleSectionCard(
              icon: Icons.push_pin_rounded,
              badgeBg: const Color(0xFFDDD6FE),
              badgeFg: const Color(0xFF5B21B6),
              title: 'Champs épinglés',
              count: activePinned.length,
              expanded: _showPinned,
              onToggle: () => setState(() => _showPinned = !_showPinned),
              emptyLabel: '',
              children: [
                for (int i = 0; i < activePinned.length; i++) ...[
                  if (i > 0) Divider(height: 1, indent: 58, color: scheme.outlineVariant.withValues(alpha: 0.45)),
                  Builder(
                    builder: (_) {
                      final pin = activePinned[i];
                      final summary = itemById[pin.itemId]!;
                      return ListTile(
                        dense: true,
                        leading: ItemBrandBadge(
                          kind: summary.kind,
                          title: summary.title,
                          urls: summary.urls,
                          showWebsiteIcons: _showWebsiteIcons,
                          size: 34,
                          borderRadius: 9,
                        ),
                        title: Text(
                          '${pin.fieldLabel} · ${summary.title}',
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14),
                        ),
                        subtitle: Text(
                          pin.secret ? '•••••••• · toucher pour copier' : 'Toucher pour copier',
                          style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant),
                        ),
                        trailing: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            IconButton(
                              tooltip: 'Copier',
                              icon: const Icon(Icons.copy_rounded, size: 18),
                              onPressed: () => _copyPinnedField(pin, summary.title),
                            ),
                            IconButton(
                              tooltip: 'Désépingler',
                              icon: Icon(Icons.close_rounded, size: 18, color: scheme.onSurfaceVariant),
                              onPressed: () => _unpinField(pin),
                            ),
                          ],
                        ),
                        onTap: () => _copyPinnedField(pin, summary.title),
                      );
                    },
                  ),
                ],
              ],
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
                Builder(
                  builder: (_) {
                    final vault = _vaults[i];
                    final meta = _vaultMeta[vault.id];
                    final desc = meta?.description ?? '';
                    return ListTile(
                      leading: VaultIcon(vault.iconSlug, size: 34),
                      title: Text(vault.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                      subtitle: Text(
                        desc.isNotEmpty
                            ? '$desc · ${vault.itemCount} élément(s)'
                            : '${vault.itemCount} élément(s)',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      trailing: const Icon(Icons.chevron_right_rounded),
                      onTap: () {
                        setState(() {
                          _selectedVaultId = vault.id;
                          _tab = 1;
                        });
                        _refreshAll();
                      },
                    );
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
                onTap: _openAddAccountSheet,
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

  List<MobileItemSummary> _sortItems(List<MobileItemSummary> items) {
    final sorted = List<MobileItemSummary>.from(items);
    switch (_sortMode) {
      case ItemSortMode.titleAsc:
        sorted.sort((a, b) => a.title.toLowerCase().compareTo(b.title.toLowerCase()));
      case ItemSortMode.titleDesc:
        sorted.sort((a, b) => b.title.toLowerCase().compareTo(a.title.toLowerCase()));
      case ItemSortMode.updatedDesc:
        sorted.sort((a, b) => b.updatedMs.compareTo(a.updatedMs));
      case ItemSortMode.mostUsed:
        sorted.sort((a, b) {
          final ca = _itemUsage[a.id]?.count ?? 0;
          final cb = _itemUsage[b.id]?.count ?? 0;
          if (cb != ca) return cb.compareTo(ca);
          return a.title.toLowerCase().compareTo(b.title.toLowerCase());
        });
      case ItemSortMode.recentlyUsed:
        sorted.sort((a, b) {
          final ta = _itemUsage[a.id]?.lastUsedMs ?? 0;
          final tb = _itemUsage[b.id]?.lastUsedMs ?? 0;
          if (tb != ta) return tb.compareTo(ta);
          return b.updatedMs.compareTo(a.updatedMs);
        });
    }
    return sorted;
  }

  Future<void> _setSortMode(ItemSortMode mode) async {
    setState(() => _sortMode = mode);
    await BiometricStore.saveItemSortMode(mode);
  }

  Future<void> _swipeArchiveOrDelete(MobileItemSummary item, DismissDirection direction) async {
    final isArchive = direction == DismissDirection.startToEnd;
    try {
      if (isArchive) {
        final targetArchived = _section != 'archived';
        await archiveItem(itemId: item.id, archived: targetArchived);
        await _refreshAll(silent: true);
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text(
              targetArchived
                  ? '« ${item.title} » archivé.'
                  : '« ${item.title} » désarchivé.',
            ),
            action: SnackBarAction(
              label: 'Annuler',
              onPressed: () async {
                await archiveItem(itemId: item.id, archived: !targetArchived);
                await _refreshAll(silent: true);
              },
            ),
          ),
        );
      } else {
        await deleteItem(itemId: item.id);
        await _refreshAll(silent: true);
        if (!mounted) return;
        ScaffoldMessenger.of(context).showSnackBar(
          SnackBar(
            content: Text('« ${item.title} » mis à la corbeille.'),
            action: SnackBarAction(
              label: 'Annuler',
              onPressed: () async {
                await restoreItem(itemId: item.id);
                await _refreshAll(silent: true);
              },
            ),
          ),
        );
      }
    } catch (err) {
      _snack('Action impossible : $err');
    }
  }

  Widget _buildItemsTab() {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final needle = _itemsSearchQuery.trim();
    final byCategory = _categoryFilter == 'all'
        ? _filteredItems
        : _filteredItems.where((it) => it.kind == _categoryFilter).toList();
    final displayed = needle.isNotEmpty
        ? rankItemsForSearch(byCategory, needle)
        : _sortItems(byCategory);

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 8),
          child: Row(
            children: [
              Expanded(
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
                    fillColor: isDark
                        ? const Color(0xFF1D2028)
                        : scheme.surfaceContainerHighest.withValues(alpha: 0.65),
                    contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(14),
                      borderSide: BorderSide.none,
                    ),
                  ),
                ),
              ),
              const SizedBox(width: 8),
              PopupMenuButton<ItemSortMode>(
                tooltip: 'Trier les éléments',
                initialValue: _sortMode,
                onSelected: _setSortMode,
                itemBuilder: (_) => [
                  for (final entry in const [
                    (ItemSortMode.titleAsc, 'Titre (A → Z)'),
                    (ItemSortMode.titleDesc, 'Titre (Z → A)'),
                    (ItemSortMode.updatedDesc, 'Modifié récemment'),
                    (ItemSortMode.mostUsed, 'Les plus utilisés'),
                    (ItemSortMode.recentlyUsed, 'Récemment utilisés'),
                  ])
                    PopupMenuItem(
                      value: entry.$1,
                      child: Row(
                        children: [
                          SizedBox(
                            width: 22,
                            child: _sortMode == entry.$1
                                ? Icon(Icons.check_rounded, size: 18, color: scheme.primary)
                                : null,
                          ),
                          Text(entry.$2),
                        ],
                      ),
                    ),
                ],
                child: Container(
                  width: 44,
                  height: 44,
                  decoration: BoxDecoration(
                    color: isDark
                        ? const Color(0xFF1D2028)
                        : scheme.surfaceContainerHighest.withValues(alpha: 0.65),
                    borderRadius: BorderRadius.circular(14),
                  ),
                  child: Icon(
                    Icons.swap_vert_rounded,
                    size: 21,
                    color: _sortMode == ItemSortMode.titleAsc
                        ? scheme.onSurfaceVariant
                        : scheme.primary,
                  ),
                ),
              ),
            ],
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
                        itemBuilder: (_, idx) {
                          final item = displayed[idx];
                          final card = Card(child: _buildItemTile(item));
                          if (_section == 'trash') return card;
                          return Dismissible(
                            key: ValueKey('swipe_${_section}_${item.id}'),
                            background: Container(
                              decoration: BoxDecoration(
                                color: const Color(0xFF7C3AED),
                                borderRadius: BorderRadius.circular(16),
                              ),
                              alignment: Alignment.centerLeft,
                              padding: const EdgeInsets.symmetric(horizontal: 20),
                              child: Row(
                                children: [
                                  Icon(
                                    _section == 'archived'
                                        ? Icons.unarchive_rounded
                                        : Icons.archive_rounded,
                                    color: Colors.white,
                                  ),
                                  const SizedBox(width: 8),
                                  Text(
                                    _section == 'archived' ? 'Désarchiver' : 'Archiver',
                                    style: const TextStyle(
                                      color: Colors.white,
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                ],
                              ),
                            ),
                            secondaryBackground: Container(
                              decoration: BoxDecoration(
                                color: const Color(0xFFDC2626),
                                borderRadius: BorderRadius.circular(16),
                              ),
                              alignment: Alignment.centerRight,
                              padding: const EdgeInsets.symmetric(horizontal: 20),
                              child: const Row(
                                mainAxisAlignment: MainAxisAlignment.end,
                                children: [
                                  Text(
                                    'Corbeille',
                                    style: TextStyle(
                                      color: Colors.white,
                                      fontWeight: FontWeight.w700,
                                    ),
                                  ),
                                  SizedBox(width: 8),
                                  Icon(Icons.delete_outline_rounded, color: Colors.white),
                                ],
                              ),
                            ),
                            confirmDismiss: (direction) async {
                              await _swipeArchiveOrDelete(item, direction);
                              return false;
                            },
                            child: card,
                          );
                        },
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
                        _SecurityScoreGauge(score: audit.score),
                        const SizedBox(width: 14),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              const Text('Bilan de sécurité local', style: TextStyle(fontWeight: FontWeight.w700, fontSize: 16)),
                              const SizedBox(height: 2),
                              Text(
                                '${audit.totalLogins} identifiant(s) analysé(s) en Rust sur cet appareil',
                                style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant),
                              ),
                              if (audit.totalLogins > 0) ...[
                                const SizedBox(height: 8),
                                _PasswordBreakdownBar(
                                  total: audit.totalLogins,
                                  weak: audit.weakIds.length,
                                  reused: audit.reusedIds.length,
                                ),
                              ],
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
          if (audit == null)
            Padding(
              padding: const EdgeInsets.fromLTRB(8, 28, 8, 0),
              child: Text(
                'Le bilan se calcule sur cet appareil.',
                textAlign: TextAlign.center,
                style: TextStyle(fontSize: 13.5, color: scheme.onSurfaceVariant),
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
    if (!_accountVerified) {
      return const Scaffold(body: Center(child: CircularProgressIndicator()));
    }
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

class _SecurityScoreGauge extends StatelessWidget {
  final int score;

  const _SecurityScoreGauge({required this.score});

  @override
  Widget build(BuildContext context) {
    final clamped = score.clamp(0, 100);
    final Color color = clamped >= 80
        ? const Color(0xFF16A34A)
        : clamped >= 55
            ? const Color(0xFFD97706)
            : const Color(0xFFDC2626);
    final track = Theme.of(context).colorScheme.outlineVariant.withValues(alpha: 0.35);

    return SizedBox(
      width: 78,
      height: 54,
      child: Stack(
        alignment: Alignment.bottomCenter,
        children: [
          CustomPaint(
            size: const Size(78, 48),
            painter: _SemiCircleGaugePainter(
              progress: clamped / 100.0,
              color: color,
              trackColor: track,
            ),
          ),
          Padding(
            padding: const EdgeInsets.only(bottom: 2),
            child: Text(
              '$clamped',
              style: TextStyle(
                fontSize: 21,
                fontWeight: FontWeight.w800,
                color: color,
                height: 1.0,
              ),
            ),
          ),
        ],
      ),
    );
  }
}

class _SemiCircleGaugePainter extends CustomPainter {
  final double progress;
  final Color color;
  final Color trackColor;

  const _SemiCircleGaugePainter({
    required this.progress,
    required this.color,
    required this.trackColor,
  });

  @override
  void paint(Canvas canvas, Size size) {
    final stroke = 7.0;
    final rect = Rect.fromLTWH(
      stroke / 2,
      stroke / 2,
      size.width - stroke,
      (size.height - stroke / 2) * 2,
    );
    final bgPaint = Paint()
      ..color = trackColor
      ..style = PaintingStyle.stroke
      ..strokeWidth = stroke
      ..strokeCap = StrokeCap.round;
    final fgPaint = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = stroke
      ..strokeCap = StrokeCap.round;

    canvas.drawArc(rect, math.pi, math.pi, false, bgPaint);
    if (progress > 0) {
      canvas.drawArc(rect, math.pi, math.pi * progress.clamp(0.0, 1.0), false, fgPaint);
    }
  }

  @override
  bool shouldRepaint(covariant _SemiCircleGaugePainter old) =>
      old.progress != progress || old.color != color || old.trackColor != trackColor;
}

class _PasswordBreakdownBar extends StatelessWidget {
  final int total;
  final int weak;
  final int reused;

  const _PasswordBreakdownBar({
    required this.total,
    required this.weak,
    required this.reused,
  });

  @override
  Widget build(BuildContext context) {
    final flagged = (weak + reused).clamp(0, total);
    final strong = (total - flagged).clamp(0, total);
    final flexStrong = strong == 0 && flagged == 0 ? 1 : strong;
    return ClipRRect(
      borderRadius: BorderRadius.circular(999),
      child: SizedBox(
        height: 6,
        child: Row(
          children: [
            if (flexStrong > 0)
              Expanded(
                flex: flexStrong,
                child: Container(color: const Color(0xFF16A34A)),
              ),
            if (reused > 0)
              Expanded(
                flex: reused,
                child: Container(color: const Color(0xFFD97706)),
              ),
            if (weak > 0)
              Expanded(
                flex: weak,
                child: Container(color: const Color(0xFFDC2626)),
              ),
          ],
        ),
      ),
    );
  }
}

class _NewVaultDraft {
  const _NewVaultDraft({required this.name, required this.description, required this.iconKey});

  final String name;
  final String description;
  final String iconKey;
}

/// Owns its text controllers so they are disposed only once the dialog route
/// is fully gone, not while its closing animation still renders the fields.
class _CreateVaultDialog extends StatefulWidget {
  const _CreateVaultDialog();

  @override
  State<_CreateVaultDialog> createState() => _CreateVaultDialogState();
}

class _CreateVaultDialogState extends State<_CreateVaultDialog> {
  final _nameCtrl = TextEditingController();
  final _descCtrl = TextEditingController();
  var _selectedIcon = '';

  @override
  void dispose() {
    _nameCtrl.dispose();
    _descCtrl.dispose();
    super.dispose();
  }

  void _submit() {
    final name = _nameCtrl.text.trim();
    if (name.isEmpty) {
      Navigator.of(context).pop();
      return;
    }
    Navigator.of(context).pop(
      _NewVaultDraft(name: name, description: _descCtrl.text.trim(), iconKey: _selectedIcon),
    );
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return AlertDialog(
      title: const Text('Nouveau coffre'),
      content: SingleChildScrollView(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            TextField(
              controller: _nameCtrl,
              autofocus: true,
              decoration: const InputDecoration(
                labelText: 'Nom du coffre',
                hintText: 'Travail, Famille…',
              ),
            ),
            const SizedBox(height: 10),
            TextField(
              controller: _descCtrl,
              maxLines: 2,
              decoration: const InputDecoration(
                labelText: 'Description (optionnel)',
                hintText: 'Ex. Comptes pros, Banques…',
              ),
            ),
            const SizedBox(height: 14),
            Text(
              'Icône',
              style: TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 8),
            VaultIconPicker(
              selected: _selectedIcon,
              onSelected: (slug) => setState(() => _selectedIcon = slug),
            ),
          ],
        ),
      ),
      actions: [
        TextButton(onPressed: () => Navigator.of(context).pop(), child: const Text('Annuler')),
        FilledButton(onPressed: _submit, child: const Text('Créer')),
      ],
    );
  }
}


String credentialTransferError(String code) {
  final fr = WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
  if (code == 'missing_transfer_token') {
    return fr
        ? 'Autorisation manquante. Relancez le transfert depuis l’application source.'
        : 'Missing authorization. Start the transfer again in the source app.';
  }
  return fr
      ? 'Le transfert a échoué. Vérifiez le compte source avant de réessayer.'
      : 'Transfer failed. Check the source account before retrying.';
}

/// Limit the confirmation to the source name. A payload can contain passwords and keys.
String? credentialTransferSource(String payload) {
  final document = jsonDecode(payload);
  if (document is! Map || document['accounts'] is! List) return null;
  final accounts = document['accounts'] as List;
  if (accounts.length != 1 || accounts.first is! Map) return null;
  final account = accounts.first as Map;
  final labels = [document['exporter'], account['email'], account['userName']]
      .whereType<String>()
      .map((label) => label.trim())
      .where((label) => label.isNotEmpty)
      .take(2);
  return labels.isEmpty ? null : labels.join(' · ');
}

String credentialTransferSummary(MobileCxfReport report, {required bool french}) {
  final deferred = report.itemsDeferred;
  final keys = report.passkeysDeferred;
  return [
    if (report.passkeysCount == BigInt.zero)
      french ? 'Aucune clé d’accès reçue dans ce transfert.' : 'No passkeys were received in this transfer.',
    if (keys > BigInt.zero)
      french ? 'Clés d’accès non importées : $keys.' : 'Passkeys not imported: $keys.',
    if (deferred > BigInt.zero)
      french
          ? 'À vérifier : $deferred ${deferred == BigInt.one ? "fiche" : "fiches"}.'
          : 'To review: $deferred ${deferred == BigInt.one ? "entry" : "entries"}.',
    if (keys > BigInt.zero || deferred > BigInt.zero)
      french ? 'Consultez le détail pour connaître les motifs.' : 'See details for the reasons.',
  ].join(' ');
}

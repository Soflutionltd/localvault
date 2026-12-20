import 'dart:convert';
import 'package:mobile/widgets/activity_labels.dart';
import 'package:mobile/widgets/transfer_page.dart';
import 'package:mobile/widgets/transfer_status.dart';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/vault_icon.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:mobile/widgets/privacy_policy_tile.dart';
import 'package:mobile/screens/account_totp_page.dart';
import 'package:mobile/screens/add_account_sheet.dart';
import 'package:mobile/screens/google_auth_import_screen.dart';
import 'package:mobile/screens/onboarding_steps.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/password_generator_sheet.dart';
import 'package:qr_flutter/qr_flutter.dart';

// Flutter supplies these from the same build options as the native app metadata.
const appVersionLabel = '$appBuildName ($appBuildNumber)';

class SettingsScreen extends StatefulWidget {
  final VoidCallback onOpenJournal;
  final List<MobileAccount> accounts;
  final MobileAccount? activeAccount;
  final List<MobileVault> vaults;
  final String? defaultVaultId;
  final Future<void> Function(String? vaultId) onDefaultVaultChanged;
  final Future<void> Function() onCreateVault;
  final Future<void> Function() onManageAccounts;
  final String biometricLabel;
  final bool biometricSupported;
  final bool biometricEnabled;
  final Future<bool> Function(bool enable) onToggleBiometric;
  final LockPolicy lockPolicy;
  final ValueChanged<LockPolicy> onLockPolicyChanged;
  final bool hasRecovery;
  final Future<bool> Function() onCreateRecovery;
  final bool autoClearClipboard;
  final Future<void> Function(bool enabled) onAutoClearClipboardChanged;
  final VoidCallback onLock;
  final Future<void> Function() onLockAndSuspendBiometrics;
  final bool autofillSupported;
  final bool autofillEnabled;
  final Future<bool> Function() onAutofillClosed;
  final bool showWebsiteIcons;
  final Future<void> Function(bool value) onShowWebsiteIcons;
  final bool hibpEnabled;
  final Future<void> Function(bool value) onHibpChanged;
  final int tfaDomainCount;
  final bool icloudAutoBackup;
  final bool icloudAvailable;
  final Future<bool> Function(bool enable) onToggleIcloud;
  final Future<void> Function() onAddGuardian;
  final Future<void> Function(MobileGuardedVaultSummary vault) onShowGuardianRestoreQr;
  final Future<void> Function() onImport1Pux;
  final Future<void> Function() onImportCxf;

  const SettingsScreen({
    required this.onOpenJournal,
    super.key,
    required this.accounts,
    required this.activeAccount,
    required this.vaults,
    required this.defaultVaultId,
    required this.onDefaultVaultChanged,
    required this.onCreateVault,
    required this.onManageAccounts,
    required this.biometricLabel,
    required this.biometricSupported,
    required this.biometricEnabled,
    required this.onToggleBiometric,
    required this.lockPolicy,
    required this.onLockPolicyChanged,
    required this.hasRecovery,
    required this.onCreateRecovery,
    required this.autoClearClipboard,
    required this.onAutoClearClipboardChanged,
    required this.onLock,
    required this.onLockAndSuspendBiometrics,
    required this.autofillSupported,
    required this.autofillEnabled,
    required this.onAutofillClosed,
    required this.showWebsiteIcons,
    required this.onShowWebsiteIcons,
    required this.hibpEnabled,
    required this.onHibpChanged,
    required this.tfaDomainCount,
    required this.icloudAutoBackup,
    required this.icloudAvailable,
    required this.onToggleIcloud,
    required this.onAddGuardian,
    required this.onShowGuardianRestoreQr,
    required this.onImport1Pux,
    required this.onImportCxf,
  });

  @override
  State<SettingsScreen> createState() => _SettingsScreenState();
}

class _SettingsScreenState extends State<SettingsScreen> {
  late bool _biometricEnabled;
  late LockPolicy _lockPolicy;
  late bool _hasRecovery;
  late bool _autoClearClipboard;
  late bool _autofillEnabled;
  late bool _showWebsiteIcons;
  late bool _hibpEnabled;
  late bool _icloudAutoBackup;
  String? _defaultVaultId;
  late List<MobileVault> _vaults;

  @override
  void initState() {
    super.initState();
    _biometricEnabled = widget.biometricEnabled;
    _lockPolicy = widget.lockPolicy;
    _hasRecovery = widget.hasRecovery;
    _autoClearClipboard = widget.autoClearClipboard;
    _autofillEnabled = widget.autofillEnabled;
    _showWebsiteIcons = widget.showWebsiteIcons;
    _hibpEnabled = widget.hibpEnabled;
    _icloudAutoBackup = widget.icloudAutoBackup;
    _defaultVaultId = widget.defaultVaultId;
    _vaults = List<MobileVault>.from(widget.vaults);
  }

  void _closeAllSettings() {
    Navigator.of(context).popUntil((route) => route.isFirst);
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 2)),
    );
  }

  String get _effectiveDefaultVaultId {
    if (_defaultVaultId != null && _vaults.any((v) => v.id == _defaultVaultId)) {
      return _defaultVaultId!;
    }
    return _vaults.isNotEmpty ? _vaults.first.id : '';
  }

  Future<void> _openGoogleAuthImport() async {
    final targetVault = _effectiveDefaultVaultId;
    if (targetVault.isEmpty) {
      _snack('Aucun coffre disponible.');
      return;
    }
    await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => GoogleAuthImportScreen(
          defaultVaultId: targetVault,
          showWebsiteIcons: _showWebsiteIcons,
        ),
      ),
    );
  }

  Future<void> _exportLvbk() async {
    try {
      final bytes = await exportAutoBackupBytes();
      final stamp = DateTime.now().millisecondsSinceEpoch;
      final saved = await FilePicker.saveFile(
        dialogTitle: 'Enregistrer la sauvegarde chiffrée (.lvbk)',
        fileName: 'localvault-$stamp.lvbk',
        bytes: bytes,
      );
      if (saved != null) _snack('Sauvegarde chiffrée .lvbk enregistrée.');
    } catch (err) {
      _snack(err.toString());
    }
  }

  String _exportError(Object error) {
    const text = transferText;
    final message = error.toString();
    if (message.contains('Source account changed')) {
      return text('The account changed. Start again.', 'Le compte a changé. Recommencez.');
    }
    if (message.contains('Source account locked')) {
      return text('Unlock the selected account first.', 'Déverrouillez d’abord le compte sélectionné.');
    }
    if (message.contains('DEVICE_PROOF_REQUIRED')) {
      return text('Verify this device before exporting.', 'Validez cet appareil avant d’exporter.');
    }
    return text('Export interrupted. Check account access.', 'Export interrompu. Vérifiez l’accès au compte.');
  }

  Future<void> _exportCxf() async {
    final account = widget.activeAccount;
    if (account == null) {
      _snack(transferText('Unlock the account first.', 'Déverrouillez d’abord le compte.'));
      return;
    }
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Exporter en FIDO CXF (.cxf) ?'),
        content: const Text(
          'Ce fichier portable contient vos mots de passe, codes 2FA et clés d\'accès en clair. Supprimez-le juste après l\'import.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: const Text('Annuler')),
          FilledButton(onPressed: () => Navigator.of(ctx).pop(true), child: const Text('Exporter .cxf')),
        ],
      ),
    );
    if (confirmed != true || !mounted) return;
    try {
      final exported = await exportCxfJson(accountId: account.id);
      final stamp = DateTime.now().millisecondsSinceEpoch;
      final saved = await FilePicker.saveFile(
        dialogTitle: 'Enregistrer l\'export FIDO CXF (.cxf)',
        fileName: 'localvault-$stamp.cxf',
        bytes: Uint8List.fromList(utf8.encode(exported.json)),
      );
      if (saved != null) {
        final passkeyNote = exported.passkeysExported > BigInt.zero
            ? ' dont ${exported.passkeysExported} clé(s) d\'accès'
            : '';
        _snack('Export .cxf enregistré (${exported.itemsExported} élément(s)$passkeyNote).');
      }
    } catch (err) {
      if (mounted) _snack(_exportError(err));
    }
  }

  bool _exportBusy = false;

  Future<void> _transferToOtherApp() async {
    if (_exportBusy) return;
    _exportBusy = true;
    const text = transferText;
    try {
      final supported = await CredentialExchangeBridge.canExport();
      if (!mounted) return;
      if (!supported) {
        _snack(text('Direct transfer requires iOS 26.', 'Le transfert direct nécessite iOS 26.'));
        return;
      }
      final account = (await listAccounts()).where((a) => a.active && a.unlocked).firstOrNull;
      if (!mounted) return;
      if (account == null || account.id != widget.activeAccount?.id) {
        _snack(text('Unlock the selected account first.', 'Déverrouillez d’abord le compte sélectionné.'));
        return;
      }
      final name = account.name.trim().isEmpty ? account.email.trim() : account.name.trim();
      if (name.isEmpty) {
        _snack(text('Account name unavailable.', 'Nom du compte indisponible.'));
        return;
      }
      final approved = await Navigator.of(context).push<bool>(MaterialPageRoute(
        builder: (_) => ExportApprovalPage(name: name, vaults: account.vaultCount),
      ));
      if (!mounted || approved != true) return;
      final exported = await exportCxfJson(accountId: account.id);
      if (!mounted) return;
      final current = (await listAccounts()).where((a) => a.active && a.unlocked).firstOrNull;
      if (!mounted) return;
      if (current?.id != account.id || current?.vaultCount != account.vaultCount || current?.name != account.name) {
        _snack(text('The account changed. Start again.', 'Le compte a changé. Recommencez.'));
        return;
      }
      final ok = await CredentialExchangeBridge.exportCxfPayload(exported.json);
      if (!mounted) return;
      _snack(ok
          ? text('Transfer complete. Entries: ${exported.itemsExported}. Passkeys: ${exported.passkeysExported}.',
              'Transfert terminé. Fiches : ${exported.itemsExported}. Clés : ${exported.passkeysExported}.')
          : text('Transfer cancelled.', 'Transfert annulé.'));
    } catch (error) {
      if (mounted) _snack(_exportError(error));
    } finally {
      _exportBusy = false;
    }
  }

  Future<void> _copyIdentityCard() async {
    try {
      final card = await getIdentityCard();
      await Clipboard.setData(ClipboardData(text: card));
      _snack('Carte d\'identité copiée.');
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _openAutofill() async {
    await Navigator.of(context).push(
      MaterialPageRoute(builder: (_) => const AutofillSetupScreen()),
    );
    final enabled = await widget.onAutofillClosed();
    if (mounted) setState(() => _autofillEnabled = enabled);
  }

  Future<bool> _toggleBiometric(bool enable) async {
    final now = await widget.onToggleBiometric(enable);
    if (mounted) setState(() => _biometricEnabled = now);
    return now;
  }

  Future<bool> _createRecovery() async {
    final created = await widget.onCreateRecovery();
    if (created && mounted) setState(() => _hasRecovery = true);
    return created;
  }

  Future<bool> _toggleIcloud(bool enable) async {
    final now = await widget.onToggleIcloud(enable);
    if (mounted) setState(() => _icloudAutoBackup = now);
    return now;
  }

  void _openAccountsPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _AccountDetailPage(
          account: widget.activeAccount,
          accountsCount: widget.accounts.length,
          hasRecovery: _hasRecovery,
          onDone: _closeAllSettings,
          onCreateRecovery: _createRecovery,
          onOpenDevices: () {
            Navigator.of(context).push(
              MaterialPageRoute(builder: (_) => _DevicesPage(onDone: _closeAllSettings)),
            );
          },
          onManageAccounts: () async {
            _closeAllSettings();
            await widget.onManageAccounts();
          },
        ),
      ),
    );
  }

  void _openVaultsPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _VaultsPage(
          vaults: _vaults,
          defaultVaultId: _defaultVaultId,
          onDone: _closeAllSettings,
          onVaultsChanged: (fresh) => setState(() => _vaults = fresh),
          onSelectDefault: (id) async {
            setState(() => _defaultVaultId = id);
            await widget.onDefaultVaultChanged(id);
          },
          onCreateVault: () async {
            await widget.onCreateVault();
            try {
              final fresh = await listVaults();
              if (mounted) setState(() => _vaults = fresh);
            } catch (_) {}
          },
        ),
      ),
    );
  }

  void _openGeneralPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _GeneralPage(
          vaults: _vaults,
          defaultVaultId: _defaultVaultId,
          onDone: _closeAllSettings,
          onDefaultVaultChanged: (id) async {
            setState(() => _defaultVaultId = id);
            await widget.onDefaultVaultChanged(id);
          },
          onOpenGenerator: () {
            Navigator.of(context).push(
              MaterialPageRoute(builder: (_) => _GeneratorPage(onDone: _closeAllSettings)),
            );
          },
        ),
      ),
    );
  }

  void _openSecurityPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _SecuritySettingsPage(
          onOpenJournal: widget.onOpenJournal,
          biometricLabel: widget.biometricLabel,
          biometricSupported: widget.biometricSupported,
          biometricEnabled: _biometricEnabled,
          lockPolicy: _lockPolicy,
          hasRecovery: _hasRecovery,
          autoClearClipboard: _autoClearClipboard,
          onDone: _closeAllSettings,
          onToggleBiometric: _toggleBiometric,
          onLockPolicyChanged: (policy) {
            if (mounted) setState(() => _lockPolicy = policy);
            widget.onLockPolicyChanged(policy);
          },
          onCreateRecovery: _createRecovery,
          onAutoClearClipboardChanged: (enabled) async {
            if (mounted) setState(() => _autoClearClipboard = enabled);
            await widget.onAutoClearClipboardChanged(enabled);
          },
          onLockAndSuspendBiometrics: () async {
            _closeAllSettings();
            await widget.onLockAndSuspendBiometrics();
          },
        ),
      ),
    );
  }

  void _openPrivacyPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _PrivacySettingsPage(
          showWebsiteIcons: _showWebsiteIcons,
          hibpEnabled: _hibpEnabled,
          tfaDomainCount: widget.tfaDomainCount,
          onDone: _closeAllSettings,
          onShowWebsiteIcons: (value) async {
            if (mounted) setState(() => _showWebsiteIcons = value);
            await widget.onShowWebsiteIcons(value);
          },
          onHibpChanged: (value) async {
            if (mounted) setState(() => _hibpEnabled = value);
            await widget.onHibpChanged(value);
          },
        ),
      ),
    );
  }

  void _openBackupAndDevicesPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _BackupAndDevicesPage(
          icloudAutoBackup: _icloudAutoBackup,
          icloudAvailable: widget.icloudAvailable,
          onDone: _closeAllSettings,
          onToggleIcloud: _toggleIcloud,
          onAddGuardian: widget.onAddGuardian,
          onShowGuardianRestoreQr: widget.onShowGuardianRestoreQr,
          onCopyIdentityCard: _copyIdentityCard,
          onExportLvbk: _exportLvbk,
          onOpenDevices: () {
            Navigator.of(context).push(
              MaterialPageRoute(builder: (_) => _DevicesPage(onDone: _closeAllSettings)),
            );
          },
        ),
      ),
    );
  }

  void _openAdvancedPage() {
    Navigator.of(context).push(
      MaterialPageRoute(
        builder: (_) => _AdvancedSettingsPage(
          onDone: _closeAllSettings,
          onImportGoogleAuth: _openGoogleAuthImport,
          onImport1Pux: widget.onImport1Pux,
          onImportCxf: widget.onImportCxf,
          onExportLvbk: _exportLvbk,
          onExportCxf: _exportCxf,
          onTransferToOtherApp: _transferToOtherApp,
        ),
      ),
    );
  }

  void _openAboutPage() {
    Navigator.of(context).push(
      MaterialPageRoute(builder: (_) => _AboutPage(onDone: _closeAllSettings)),
    );
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        automaticallyImplyLeading: false,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: () => Navigator.of(context).pop()),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 0, 16, 36),
        children: [
          const Padding(
            padding: EdgeInsets.fromLTRB(4, 2, 4, 16),
            child: Text(
              'Réglages',
              style: TextStyle(fontSize: 32, fontWeight: FontWeight.w800, letterSpacing: -0.5),
            ),
          ),
          _SettingsGroup(
            children: [
              _SettingsNavRow(
                icon: Icons.person_outline_rounded,
                iconBg: const Color(0xFFDCFCE7),
                iconColor: const Color(0xFF15803D),
                title: 'Comptes',
                onTap: _openAccountsPage,
              ),
              _SettingsNavRow(
                icon: Icons.folder_copy_outlined,
                iconBg: const Color(0xFFF3E8FF),
                iconColor: const Color(0xFF7E22CE),
                title: 'Coffres',
                onTap: _openVaultsPage,
              ),
            ],
          ),
          const SizedBox(height: 16),
          _SettingsGroup(
            children: [
              _SettingsNavRow(
                icon: Icons.settings_outlined,
                iconBg: const Color(0xFFDBEAFE),
                iconColor: const Color(0xFF1D4ED8),
                title: 'Général',
                onTap: _openGeneralPage,
              ),
              _SettingsNavRow(
                icon: Icons.lock_outline_rounded,
                iconBg: const Color(0xFFFEF3C7),
                iconColor: const Color(0xFFB45309),
                title: 'Sécurité',
                onTap: _openSecurityPage,
              ),
              _SettingsNavRow(
                icon: Icons.verified_user_outlined,
                iconBg: const Color(0xFFD1FAE5),
                iconColor: const Color(0xFF047857),
                title: 'Confidentialité',
                onTap: _openPrivacyPage,
              ),
              if (Platform.isIOS)
                _SettingsNavRow(
                  icon: Icons.explore_outlined,
                  iconBg: const Color(0xFFCFFAFE),
                  iconColor: const Color(0xFF0E7490),
                  title: 'Extension Safari',
                  onTap: () {
                    Navigator.of(context).push(
                      MaterialPageRoute(
                        builder: (_) => _SafariExtensionPage(onDone: _closeAllSettings),
                      ),
                    );
                  },
                ),
              if (widget.autofillSupported)
                _SettingsNavRow(
                  icon: Icons.password_rounded,
                  iconBg: const Color(0xFFE5E7EB),
                  iconColor: const Color(0xFF374151),
                  title: 'Remplissage automatique',
                  trailingValue: _autofillEnabled ? 'Activé' : null,
                  onTap: _openAutofill,
                ),
            ],
          ),
          const SizedBox(height: 16),
          _SettingsGroup(
            children: [
              _SettingsNavRow(
                icon: Icons.cloud_sync_outlined,
                iconBg: const Color(0xFFE0E7FF),
                iconColor: const Color(0xFF4338CA),
                title: 'Sauvegarde et appareils',
                onTap: _openBackupAndDevicesPage,
              ),
              if (Platform.isIOS)
                _SettingsNavRow(
                  icon: Icons.ios_share_rounded,
                  iconBg: const Color(0xFFE0E7FF),
                  iconColor: const Color(0xFF4338CA),
                  title: transferText('Export my data', 'Exporter mes données'),
                  onTap: _transferToOtherApp,
                ),
            ],
          ),
          const SizedBox(height: 14),
          _SettingsGroup(
            children: [
              _SettingsNavRow(
                icon: Icons.tune_rounded,
                iconBg: const Color(0xFFCFFAFE),
                iconColor: const Color(0xFF0369A1),
                title: 'Avancé',
                onTap: _openAdvancedPage,
              ),
            ],
          ),
          const SizedBox(height: 14),
          _SettingsGroup(
            children: [
              _SettingsNavRow(
                icon: Icons.shield_outlined,
                iconBg: const Color(0xFFDBEAFE),
                iconColor: const Color(0xFF1A6DFF),
                title: 'À propos',
                onTap: _openAboutPage,
              ),
            ],
          ),
          const SizedBox(height: 22),
          _SettingsGroup(
            children: [
              ListTile(
                leading: Icon(Icons.lock_rounded, color: scheme.error),
                title: Text(
                  'Verrouiller LocalVault',
                  style: TextStyle(color: scheme.error, fontWeight: FontWeight.w600),
                ),
                onTap: () {
                  Navigator.of(context).pop();
                  widget.onLock();
                },
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _DonePillButton extends StatelessWidget {
  final VoidCallback onPressed;

  const _DonePillButton({required this.onPressed});

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Material(
      color: isDark ? const Color(0xFF23262F) : Colors.white,
      borderRadius: BorderRadius.circular(999),
      child: InkWell(
        borderRadius: BorderRadius.circular(999),
        onTap: onPressed,
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(999),
            border: Border.all(
              color: isDark ? Colors.white12 : Colors.black.withValues(alpha: 0.08),
            ),
          ),
          child: const Text(
            'Terminé',
            style: TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
          ),
        ),
      ),
    );
  }
}

class _SettingsNavRow extends StatelessWidget {
  final IconData icon;
  final Color iconBg;
  final Color iconColor;
  final String title;
  final String? trailingValue;
  final VoidCallback onTap;

  const _SettingsNavRow({
    required this.icon,
    required this.iconBg,
    required this.iconColor,
    required this.title,
    this.trailingValue,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return ListTile(
      contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 2),
      leading: Container(
        width: 32,
        height: 32,
        decoration: BoxDecoration(
          color: isDark ? iconColor.withValues(alpha: 0.22) : iconBg,
          borderRadius: BorderRadius.circular(8),
        ),
        child: Icon(icon, size: 18, color: isDark ? iconBg : iconColor),
      ),
      title: Text(title, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w500)),
      trailing: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          if (trailingValue != null) ...[
            Text(
              trailingValue!,
              style: TextStyle(fontSize: 14, color: scheme.onSurfaceVariant),
            ),
            const SizedBox(width: 4),
          ],
          Icon(Icons.chevron_right_rounded, color: scheme.onSurfaceVariant, size: 22),
        ],
      ),
      onTap: onTap,
    );
  }
}

class _AccountDetailPage extends StatefulWidget {
  final MobileAccount? account;
  final int accountsCount;
  final bool hasRecovery;
  final VoidCallback onDone;
  final Future<bool> Function() onCreateRecovery;
  final VoidCallback onOpenDevices;
  final Future<void> Function() onManageAccounts;

  const _AccountDetailPage({
    required this.account,
    required this.accountsCount,
    required this.hasRecovery,
    required this.onDone,
    required this.onCreateRecovery,
    required this.onOpenDevices,
    required this.onManageAccounts,
  });

  @override
  State<_AccountDetailPage> createState() => _AccountDetailPageState();
}

class _AccountDetailPageState extends State<_AccountDetailPage> {
  late bool _hasRecovery;
  late String _name;
  late String _email;
  late String _color;

  @override
  void initState() {
    super.initState();
    _hasRecovery = widget.hasRecovery;
    final acc = widget.account;
    _name = (acc?.name.isNotEmpty ?? false) ? acc!.name : 'LocalVault';
    _email = acc?.email ?? '';
    _color = acc?.color ?? 'blue';
  }

  Future<void> _editAccountProfile() async {
    final acc = widget.account;
    if (acc == null) return;
    final nameCtrl = TextEditingController(text: _name);
    final emailCtrl = TextEditingController(text: _email);
    var selectedColor = _color;
    final saved = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setLocal) {
          final scheme = Theme.of(ctx).colorScheme;
          return AlertDialog(
            title: const Text('Modifier le profil du compte'),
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
        accountId: acc.id,
        name: nextName,
        email: nextEmail,
        color: selectedColor,
      );
      await BiometricStore.saveLastAccountDisplay(
        name: nextName,
        email: nextEmail,
        color: selectedColor,
      );
      if (!mounted) return;
      setState(() {
        _name = nextName;
        _email = nextEmail;
        _color = selectedColor;
      });
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Profil du compte mis à jour.'), duration: Duration(seconds: 2)),
      );
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Mise à jour impossible : $err')),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);
    final accent = accountColorFromKey(_color);
    final name = _name;
    final email = _email.isNotEmpty ? _email : 'Aucune adresse e-mail renseignée';
    final initials = name
        .trim()
        .split(RegExp(r'\s+'))
        .where((s) => s.isNotEmpty)
        .take(2)
        .map((s) => s[0].toUpperCase())
        .join();

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: accent.withValues(alpha: isDark ? 0.22 : 0.16),
        title: const Text('Compte', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.only(bottom: 32),
        children: [
          Container(
            padding: const EdgeInsets.fromLTRB(20, 12, 20, 24),
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                colors: [
                  accent.withValues(alpha: isDark ? 0.22 : 0.16),
                  accent.withValues(alpha: isDark ? 0.06 : 0.05),
                ],
              ),
            ),
            child: Column(
              children: [
                Container(
                  width: 60,
                  height: 60,
                  decoration: BoxDecoration(
                    color: accent.withValues(alpha: 0.85),
                    borderRadius: BorderRadius.circular(16),
                  ),
                  alignment: Alignment.center,
                  child: Text(
                    initials.isEmpty ? 'LV' : initials,
                    style: const TextStyle(color: Colors.white, fontSize: 22, fontWeight: FontWeight.w800),
                  ),
                ),
                const SizedBox(height: 12),
                Text(
                  name,
                  style: const TextStyle(fontSize: 24, fontWeight: FontWeight.w800),
                ),
                if (widget.account != null) ...[
                  const SizedBox(height: 8),
                  TextButton.icon(
                    onPressed: _editAccountProfile,
                    icon: const Icon(Icons.edit_outlined, size: 16),
                    label: const Text('Modifier le nom et l\'e-mail'),
                  ),
                ],
              ],
            ),
          ),
          Padding(
            padding: const EdgeInsets.fromLTRB(16, 16, 16, 0),
            child: Column(
              children: [
                _SettingsGroup(
                  children: [
                    ListTile(
                      title: Text('Adresse e-mail', style: TextStyle(fontSize: 12.5, color: scheme.primary)),
                      subtitle: Text(email, style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w500)),
                      trailing: widget.account != null
                          ? Icon(Icons.edit_outlined, size: 18, color: scheme.onSurfaceVariant)
                          : null,
                      onTap: widget.account != null ? _editAccountProfile : null,
                    ),
                    ListTile(
                      title: Text('Stockage', style: TextStyle(fontSize: 12.5, color: scheme.primary)),
                      subtitle: const Text(
                        'Chiffré en local (Argon2id + XChaCha20)',
                        style: TextStyle(fontSize: 15, fontWeight: FontWeight.w500),
                      ),
                    ),
                  ],
                ),
                const SizedBox(height: 16),
                _SettingsGroup(
                  children: [
                    _SettingsNavRow(
                      icon: Icons.vpn_key_outlined,
                      iconBg: const Color(0xFFFCE7F3),
                      iconColor: const Color(0xFFDB2777),
                      title: 'Code de récupération',
                      trailingValue: _hasRecovery ? 'Actif' : 'Non généré',
                      onTap: () async {
                        final created = await widget.onCreateRecovery();
                        if (created && mounted) setState(() => _hasRecovery = true);
                      },
                    ),
                    _SettingsNavRow(
                      icon: Icons.devices_rounded,
                      iconBg: const Color(0xFFDCFCE7),
                      iconColor: const Color(0xFF15803D),
                      title: 'Appareils liés à ce compte',
                      onTap: widget.onOpenDevices,
                    ),
                    _SettingsNavRow(
                      icon: Icons.switch_account_outlined,
                      iconBg: const Color(0xFFDBEAFE),
                      iconColor: const Color(0xFF1D4ED8),
                      title: widget.accountsCount > 1
                          ? 'Changer ou connecter un compte (${widget.accountsCount})'
                          : 'Se connecter à un autre compte',
                      onTap: widget.onManageAccounts,
                    ),
                  ],
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _VaultsPage extends StatefulWidget {
  final List<MobileVault> vaults;
  final String? defaultVaultId;
  final VoidCallback onDone;
  final Future<void> Function(String? vaultId) onSelectDefault;
  final Future<void> Function() onCreateVault;

  final ValueChanged<List<MobileVault>> onVaultsChanged;

  const _VaultsPage({
    required this.onVaultsChanged,
    required this.vaults,
    required this.defaultVaultId,
    required this.onDone,
    required this.onSelectDefault,
    required this.onCreateVault,
  });

  @override
  State<_VaultsPage> createState() => _VaultsPageState();
}

class _VaultsPageState extends State<_VaultsPage> {
  late List<MobileVault> _vaults;
  String? _defaultId;
  Map<String, VaultCustomMeta> _vaultMeta = const {};

  @override
  void initState() {
    super.initState();
    _vaults = List<MobileVault>.from(widget.vaults);
    _defaultId = widget.defaultVaultId;
    _loadMeta();
  }

  Future<void> _loadMeta() async {
    final map = await BiometricStore.readVaultMetaMap();
    if (mounted) setState(() => _vaultMeta = map);
  }

  Future<void> _editVaultAppearance(MobileVault vault) async {
    final current = _vaultMeta[vault.id] ?? const VaultCustomMeta();
    var selectedIcon = vault.iconSlug;
    final descCtrl = TextEditingController(text: current.description);
    final saved = await showDialog<bool>(
      context: context,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setLocal) {
          final scheme = Theme.of(ctx).colorScheme;
          return AlertDialog(
            title: Text('Personnaliser « ${vault.name} »'),
            content: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  TextField(
                    controller: descCtrl,
                    maxLines: 2,
                    decoration: const InputDecoration(
                      labelText: 'Description (optionnel)',
                      hintText: 'Ex. Comptes pros, Factures, Famille…',
                    ),
                  ),
                  if (vault.canManage) ...[
                    const SizedBox(height: 14),
                    Text(
                      'Icône du coffre',
                      style: TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: scheme.onSurfaceVariant),
                    ),
                    const SizedBox(height: 8),
                    VaultIconPicker(
                      selected: selectedIcon,
                      onSelected: (slug) => setLocal(() => selectedIcon = slug),
                    ),
                  ],
                ],
              ),
            ),
            actions: [
              TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: const Text('Annuler')),
              FilledButton(onPressed: () => Navigator.of(ctx).pop(true), child: const Text('Enregistrer')),
            ],
          );
        },
      ),
    );
    final nextDesc = descCtrl.text.trim();
    descCtrl.dispose();
    if (saved != true) return;
    try {
      final changed = selectedIcon != vault.iconSlug;
      if (changed) {
        await setVaultIcon(vaultId: vault.id, slug: selectedIcon);
        final fresh = await listVaults();
        if (mounted) {
          setState(() => _vaults = fresh);
          widget.onVaultsChanged(fresh);
        }
      }
      await BiometricStore.saveVaultMeta(
        vault.id,
        VaultCustomMeta(iconKey: changed ? selectedIcon : current.iconKey, description: nextDesc),
      );
      await _loadMeta();
    } catch (error) {
      if (mounted) ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(vaultIconError(error))));
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Coffres', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 10, 16, 32),
        children: [
          const _SectionLabel('Vos coffres'),
          _SettingsGroup(
            children: [
              for (final vault in _vaults)
                Builder(
                  builder: (_) {
                    final meta = _vaultMeta[vault.id];
                    final desc = meta?.description ?? '';
                    final sub = desc.isNotEmpty
                        ? '$desc · ${vault.itemCount} élément(s)${vault.id == _defaultId ? ' · Par défaut' : ''}'
                        : '${vault.itemCount} élément(s)${vault.id == _defaultId ? ' · Par défaut' : ''}';
                    return ListTile(
                      leading: VaultIcon(vault.iconSlug, size: 36),
                      title: Text(vault.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                      subtitle: Text(sub, maxLines: 2, overflow: TextOverflow.ellipsis),
                      trailing: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          if (vault.id == _defaultId)
                            Icon(Icons.check_rounded, color: scheme.primary),
                          IconButton(
                            tooltip: 'Personnaliser icône et description',
                            icon: Icon(Icons.edit_outlined, size: 19, color: scheme.onSurfaceVariant),
                            onPressed: () => _editVaultAppearance(vault),
                          ),
                        ],
                      ),
                      onTap: () async {
                        setState(() => _defaultId = vault.id);
                        await widget.onSelectDefault(vault.id);
                      },
                    );
                  },
                ),
            ],
          ),
          const _Caption('Touchez un coffre pour en faire le coffre par défaut, ou l\'icône crayon pour choisir son icône et sa description.'),
          const SizedBox(height: 16),
          _SettingsGroup(
            children: [
              ListTile(
                leading: Icon(Icons.create_new_folder_outlined, color: scheme.primary),
                title: Text('Nouveau coffre', style: TextStyle(color: scheme.primary, fontWeight: FontWeight.w600)),
                onTap: () async {
                  await widget.onCreateVault();
                  try {
                    final fresh = await listVaults();
                    final meta = await BiometricStore.readVaultMetaMap();
                    if (mounted) {
                      setState(() {
                        _vaults = fresh;
                        _vaultMeta = meta;
                      });
                    }
                  } catch (_) {}
                },
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _GeneralPage extends StatefulWidget {
  final List<MobileVault> vaults;
  final String? defaultVaultId;
  final VoidCallback onDone;
  final Future<void> Function(String? vaultId) onDefaultVaultChanged;
  final VoidCallback onOpenGenerator;

  const _GeneralPage({
    required this.vaults,
    required this.defaultVaultId,
    required this.onDone,
    required this.onDefaultVaultChanged,
    required this.onOpenGenerator,
  });

  @override
  State<_GeneralPage> createState() => _GeneralPageState();
}

class _GeneralPageState extends State<_GeneralPage> {
  String? _defaultVaultId;

  @override
  void initState() {
    super.initState();
    _defaultVaultId = widget.defaultVaultId;
  }

  String get _defaultVaultName {
    if (_defaultVaultId == null) return 'Coffre actif';
    for (final v in widget.vaults) {
      if (v.id == _defaultVaultId) return v.name;
    }
    return 'Coffre actif';
  }

  Future<void> _pickDefaultVault() async {
    final chosen = await showModalBottomSheet<String?>(
      context: context,
      showDragHandle: true,
      builder: (ctx) => SafeArea(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Padding(
              padding: EdgeInsets.fromLTRB(18, 4, 18, 8),
              child: Align(
                alignment: Alignment.centerLeft,
                child: Text(
                  'Coffre par défaut',
                  style: TextStyle(fontSize: 17, fontWeight: FontWeight.w700),
                ),
              ),
            ),
            ListTile(
              title: const Text('Coffre actif (automatique)'),
              trailing: _defaultVaultId == null ? const Icon(Icons.check_rounded) : null,
              onTap: () => Navigator.of(ctx).pop(''),
            ),
            for (final v in widget.vaults)
              ListTile(
                leading: VaultIcon(v.iconSlug, size: 36),
                title: Text(v.name),
                subtitle: Text('${v.itemCount} élément(s)'),
                trailing: _defaultVaultId == v.id ? const Icon(Icons.check_rounded) : null,
                onTap: () => Navigator.of(ctx).pop(v.id),
              ),
            const SizedBox(height: 12),
          ],
        ),
      ),
    );
    if (chosen == null || !mounted) return;
    final normalized = chosen.isEmpty ? null : chosen;
    setState(() => _defaultVaultId = normalized);
    await widget.onDefaultVaultChanged(normalized);
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Général', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
        children: [
          const _SectionLabel('Coffre par défaut'),
          _SettingsGroup(
            children: [
              ListTile(
                title: const Text('Enregistrer les nouveaux éléments dans :'),
                trailing: Text(
                  _defaultVaultName,
                  style: TextStyle(color: scheme.primary, fontWeight: FontWeight.w600, fontSize: 15),
                ),
                onTap: _pickDefaultVault,
              ),
            ],
          ),
          const _SectionLabel('Outils'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.password_rounded),
                title: const Text('Générateur de mot de passe'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: widget.onOpenGenerator,
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _SecuritySettingsPage extends StatefulWidget {
  final VoidCallback onOpenJournal;
  final String biometricLabel;
  final bool biometricSupported;
  final bool biometricEnabled;
  final LockPolicy lockPolicy;
  final bool hasRecovery;
  final bool autoClearClipboard;
  final VoidCallback onDone;
  final Future<bool> Function(bool enable) onToggleBiometric;
  final ValueChanged<LockPolicy> onLockPolicyChanged;
  final Future<bool> Function() onCreateRecovery;
  final Future<void> Function(bool enabled) onAutoClearClipboardChanged;
  final Future<void> Function() onLockAndSuspendBiometrics;

  const _SecuritySettingsPage({
    required this.onOpenJournal,
    required this.biometricLabel,
    required this.biometricSupported,
    required this.biometricEnabled,
    required this.lockPolicy,
    required this.hasRecovery,
    required this.autoClearClipboard,
    required this.onDone,
    required this.onToggleBiometric,
    required this.onLockPolicyChanged,
    required this.onCreateRecovery,
    required this.onAutoClearClipboardChanged,
    required this.onLockAndSuspendBiometrics,
  });

  @override
  State<_SecuritySettingsPage> createState() => _SecuritySettingsPageState();
}

class _SecuritySettingsPageState extends State<_SecuritySettingsPage> {
  late bool _biometricEnabled;
  late LockPolicy _lockPolicy;
  late bool _hasRecovery;
  late bool _autoClearClipboard;
  bool? _accountTotp;

  @override
  void initState() {
    super.initState();
    _biometricEnabled = widget.biometricEnabled;
    _lockPolicy = widget.lockPolicy;
    _hasRecovery = widget.hasRecovery;
    _autoClearClipboard = widget.autoClearClipboard;
    _loadAccountTotp();
  }

  Future<void> _loadAccountTotp() async {
    try {
      final enabled = await accountTotpEnabled();
      if (mounted) setState(() => _accountTotp = enabled);
    } catch (_) {
      if (mounted) setState(() => _accountTotp = null);
    }
  }

  Future<void> _openAccountTotp() async {
    final replacing = _accountTotp == true;
    final changed = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        fullscreenDialog: true,
        builder: (_) => AccountTotpPage(replacing: replacing),
      ),
    );
    if (changed != true) return;
    await _loadAccountTotp();
    if (replacing && mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('La 2FA utilise maintenant la nouvelle application, sur tous vos appareils.')),
      );
    }
  }

  Future<void> _openLockPolicy() async {
    await Navigator.of(context).push(
      MaterialPageRoute(
        builder: (ctx) => LockPolicyScreen(
          initialPolicy: _lockPolicy,
          onSaved: (policy) {
            setState(() => _lockPolicy = policy);
            widget.onLockPolicyChanged(policy);
            Navigator.of(ctx).pop();
          },
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);
    final policyLabel = _lockPolicy == LockPolicy.strict ? 'Strict' : 'Équilibré';
    final policyDelay = _lockPolicy == LockPolicy.strict ? 'Immédiat' : '10 minutes';

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Sécurité', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 36),
        children: [
          _SettingsGroup(
            children: [
              ListTile(
                title: const Text('Préréglage de déverrouillage de l\'application'),
                subtitle: Text(policyLabel, style: TextStyle(color: scheme.onSurfaceVariant)),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _openLockPolicy,
              ),
              ListTile(
                title: Text(activityText('Security activity')),
                subtitle: Text(activityText('Encrypted on this device')),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: widget.onOpenJournal,
              ),
            ],
          ),
          const _Caption('Ces paramètres s\'appliquent uniquement à cet appareil.'),
          const _SectionLabel('Déverrouiller'),
          _SettingsGroup(
            children: [
              if (widget.biometricSupported)
                SwitchListTile.adaptive(
                  title: Text('Déverrouiller avec ${widget.biometricLabel}'),
                  value: _biometricEnabled,
                  onChanged: (value) async {
                    final now = await widget.onToggleBiometric(value);
                    if (mounted) setState(() => _biometricEnabled = now);
                  },
                ),
              ListTile(
                title: const Text('Double authentification du compte'),
                subtitle: Text(
                  _accountTotp == null
                      ? '…'
                      : _accountTotp!
                          ? 'Active sur tous vos appareils · Changer d\'application'
                          : 'À activer',
                ),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _accountTotp == null ? null : _openAccountTotp,
              ),
              ListTile(
                title: const Text('Configurer le code de récupération'),
                subtitle: Text(_hasRecovery ? 'Actif' : 'Non généré'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () async {
                  final created = await widget.onCreateRecovery();
                  if (created && mounted) setState(() => _hasRecovery = true);
                },
              ),
            ],
          ),
          const _SectionLabel('Verrouillage auto'),
          _SettingsGroup(
            children: [
              ListTile(
                title: const Text('Verrouillage automatique à la fermeture'),
                trailing: Text(
                  policyDelay,
                  style: TextStyle(color: scheme.primary, fontWeight: FontWeight.w600, fontSize: 15),
                ),
                onTap: _openLockPolicy,
              ),
            ],
          ),
          const _SectionLabel('Presse-papiers'),
          _SettingsGroup(
            children: [
              SwitchListTile.adaptive(
                title: const Text('Vider le presse-papiers'),
                value: _autoClearClipboard,
                onChanged: (value) async {
                  setState(() => _autoClearClipboard = value);
                  await widget.onAutoClearClipboardChanged(value);
                },
              ),
            ],
          ),
          const _Caption('Supprime tout ce que vous avez copié après environ 90 secondes.'),
          const _SectionLabel('Suspendre la biométrie'),
          SizedBox(
            width: double.infinity,
            child: FilledButton(
              style: FilledButton.styleFrom(
                backgroundColor: const Color(0xFFCC4425),
                foregroundColor: Colors.white,
                padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
                shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
              ),
              onPressed: widget.onLockAndSuspendBiometrics,
              child: const Text(
                'Verrouiller LocalVault et suspendre la biométrie',
                textAlign: TextAlign.center,
                style: TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
              ),
            ),
          ),
          const _Caption(
            'La biométrie sera suspendue jusqu\'à ce que vous saisissiez votre mot de passe.',
          ),
        ],
      ),
    );
  }
}

class _PrivacySettingsPage extends StatefulWidget {
  final bool showWebsiteIcons;
  final bool hibpEnabled;
  final int tfaDomainCount;
  final VoidCallback onDone;
  final Future<void> Function(bool value) onShowWebsiteIcons;
  final Future<void> Function(bool value) onHibpChanged;

  const _PrivacySettingsPage({
    required this.showWebsiteIcons,
    required this.hibpEnabled,
    required this.tfaDomainCount,
    required this.onDone,
    required this.onShowWebsiteIcons,
    required this.onHibpChanged,
  });

  @override
  State<_PrivacySettingsPage> createState() => _PrivacySettingsPageState();
}

class _PrivacySettingsPageState extends State<_PrivacySettingsPage> {
  late bool _showWebsiteIcons;
  late bool _hibpEnabled;

  @override
  void initState() {
    super.initState();
    _showWebsiteIcons = widget.showWebsiteIcons;
    _hibpEnabled = widget.hibpEnabled;
  }

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Confidentialité', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 36),
        children: [
          _SettingsGroup(
            children: [
              SwitchListTile.adaptive(
                title: const Text('Afficher les icônes des applications et des sites web'),
                value: _showWebsiteIcons,
                onChanged: (value) async {
                  setState(() => _showWebsiteIcons = value);
                  await widget.onShowWebsiteIcons(value);
                },
              ),
            ],
          ),
          const _Caption(
            'Affiche les logos locaux intégrés à l\'app et des initiales colorées. Aucun téléchargement externe.',
          ),
          const _SectionLabel('Watchtower'),
          _SettingsGroup(
            children: [
              SwitchListTile.adaptive(
                title: const Text('Rechercher des mots de passe vulnérables'),
                value: _hibpEnabled,
                onChanged: (value) async {
                  setState(() => _hibpEnabled = value);
                  await widget.onHibpChanged(value);
                },
              ),
            ],
          ),
          const _Caption(
            'Compare vos mots de passe à la base haveibeenpwned.com en envoyant uniquement les 5 premiers caractères du hash (k-anonymat). Désactivé par défaut.',
          ),
          const SizedBox(height: 14),
          _SettingsGroup(
            children: [
              ListTile(
                title: const Text('Authentifications à deux facteurs'),
                subtitle: Text(
                  'Annuaire local intégré (${widget.tfaDomainCount} sites). Aucune information sur vos éléments ne sort de votre appareil.',
                ),
              ),
              const PrivacyPolicyTile(),
            ],
          ),
        ],
      ),
    );
  }
}

class _SafariExtensionPage extends StatelessWidget {
  final VoidCallback onDone;

  const _SafariExtensionPage({required this.onDone});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Extension Safari', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 16, 16, 32),
        children: [
          _SettingsGroup(
            children: [
              Padding(
                padding: const EdgeInsets.all(16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text(
                      'Configurer LocalVault pour Safari',
                      style: TextStyle(fontSize: 17, fontWeight: FontWeight.w700),
                    ),
                    const SizedBox(height: 10),
                    Text(
                      '1. Ouvrez Réglages iOS > Apps > Safari > Extensions.\n'
                      '2. Touchez LocalVault puis activez l\'extension.\n'
                      '3. Autorisez l\'accès sur « Tous les sites web » pour remplir vos identifiants et codes 2FA directement dans Safari.',
                      style: TextStyle(fontSize: 14, color: scheme.onSurfaceVariant, height: 1.5),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _AdvancedSettingsPage extends StatelessWidget {
  final VoidCallback onDone;
  final Future<void> Function() onImportGoogleAuth;
  final Future<void> Function() onImport1Pux;
  final Future<void> Function() onImportCxf;
  final Future<void> Function() onExportLvbk;
  final Future<void> Function() onExportCxf;
  final Future<void> Function() onTransferToOtherApp;

  const _AdvancedSettingsPage({
    required this.onDone,
    required this.onImportGoogleAuth,
    required this.onImport1Pux,
    required this.onImportCxf,
    required this.onExportLvbk,
    required this.onExportCxf,
    required this.onTransferToOtherApp,
  });

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Avancé', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 36),
        children: [
          const _SectionLabel('Importer les données'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.qr_code_scanner_rounded),
                title: const Text('Importer depuis Google Authenticator'),
                subtitle: const Text('Scanner des QR codes en masse ou choisir des captures'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: onImportGoogleAuth,
              ),
              ListTile(
                leading: const Icon(Icons.file_upload_outlined),
                title: const Text('Importer depuis 1Password (.1pux)'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: onImport1Pux,
              ),
              ListTile(
                leading: const Icon(Icons.key_rounded),
                title: const Text('Importer des passkeys (.cxf)'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: onImportCxf,
              ),
            ],
          ),
          const _Caption(
            'L\'import Google Authenticator associe automatiquement les 2FA à vos fiches existantes et crée celles qui manquent après votre validation.',
          ),
          const _SectionLabel('Exporter les données'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.cloud_upload_outlined),
                title: const Text('Exporter une sauvegarde chiffrée (.lvbk)'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: onExportLvbk,
              ),
              ListTile(
                leading: const Icon(Icons.key_outlined),
                title: const Text('Exporter en FIDO CXF (.cxf)'),
                subtitle: const Text('Mots de passe, 2FA et passkeys en clair'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: onExportCxf,
              ),
              if (Platform.isIOS)
                ListTile(
                  leading: const Icon(Icons.swap_horiz_rounded),
                  title: const Text('Transférer vers une autre app'),
                  subtitle: const Text('Transfert direct iOS 26'),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: onTransferToOtherApp,
                ),
            ],
          ),
          const _Caption('Exportez vos données depuis LocalVault.'),
        ],
      ),
    );
  }
}

class _AboutPage extends StatelessWidget {
  final VoidCallback onDone;

  const _AboutPage({required this.onDone});

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('À propos', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: onDone),
          ),
        ],
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 20, 16, 36),
        children: [
          Center(
            child: Container(
              width: 72,
              height: 72,
              decoration: BoxDecoration(
                color: scheme.primary,
                borderRadius: BorderRadius.circular(20),
              ),
              child: const Icon(Icons.shield_rounded, color: Colors.white, size: 40),
            ),
          ),
          const SizedBox(height: 16),
          const Text(
            'LocalVault',
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 26, fontWeight: FontWeight.w800),
          ),
          const SizedBox(height: 4),
          Text(
            'LocalVault ${Platform.isIOS ? 'iOS' : 'Android'} $appVersionLabel',
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 15, color: scheme.onSurfaceVariant),
          ),
          const SizedBox(height: 22),
          _SettingsGroup(
            children: [
              const ListTile(
                title: Text('Version', style: TextStyle(fontWeight: FontWeight.w600)),
                trailing: Text(appVersionLabel, style: TextStyle(fontSize: 15)),
              ),
              ListTile(
                title: const Text('100 % Rust · Chiffrement local', style: TextStyle(fontWeight: FontWeight.w600)),
                subtitle: Text(
                  'Coffre local Argon2id + XChaCha20-Poly1305, synchro chiffrée de bout en bout sans serveur.',
                  style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant),
                ),
              ),
            ],
          ),
          const SizedBox(height: 16),
          const _SectionLabel('Conçu par Soflution'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.code_rounded, size: 20),
                title: const Text('GitHub', style: TextStyle(fontWeight: FontWeight.w600)),
                subtitle: const Text('github.com/Soflutionltd/localvault'),
                trailing: const Icon(Icons.copy_rounded, size: 17),
                onTap: () {
                  Clipboard.setData(const ClipboardData(text: 'https://github.com/Soflutionltd/localvault'));
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Lien GitHub copié.'), duration: Duration(seconds: 2)),
                  );
                },
              ),
              ListTile(
                leading: const Icon(Icons.tag_rounded, size: 20),
                title: const Text('X (@Soflutionltd)', style: TextStyle(fontWeight: FontWeight.w600)),
                subtitle: const Text('x.com/Soflutionltd'),
                trailing: const Icon(Icons.copy_rounded, size: 17),
                onTap: () {
                  Clipboard.setData(const ClipboardData(text: 'https://x.com/Soflutionltd'));
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Lien X copié.'), duration: Duration(seconds: 2)),
                  );
                },
              ),
              ListTile(
                leading: const Icon(Icons.public_rounded, size: 20),
                title: const Text('Site web', style: TextStyle(fontWeight: FontWeight.w600)),
                subtitle: const Text('soflution.com'),
                trailing: const Icon(Icons.copy_rounded, size: 17),
                onTap: () {
                  Clipboard.setData(const ClipboardData(text: 'https://soflution.com'));
                  ScaffoldMessenger.of(context).showSnackBar(
                    const SnackBar(content: Text('Lien du site web copié.'), duration: Duration(seconds: 2)),
                  );
                },
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _BackupAndDevicesPage extends StatefulWidget {
  final bool icloudAutoBackup;
  final bool icloudAvailable;
  final VoidCallback onDone;
  final Future<bool> Function(bool enable) onToggleIcloud;
  final Future<void> Function() onAddGuardian;
  final Future<void> Function(MobileGuardedVaultSummary vault) onShowGuardianRestoreQr;
  final Future<void> Function() onCopyIdentityCard;
  final Future<void> Function() onExportLvbk;
  final VoidCallback onOpenDevices;

  const _BackupAndDevicesPage({
    required this.icloudAutoBackup,
    required this.icloudAvailable,
    required this.onDone,
    required this.onToggleIcloud,
    required this.onAddGuardian,
    required this.onShowGuardianRestoreQr,
    required this.onCopyIdentityCard,
    required this.onExportLvbk,
    required this.onOpenDevices,
  });

  @override
  State<_BackupAndDevicesPage> createState() => _BackupAndDevicesPageState();
}

class _BackupAndDevicesPageState extends State<_BackupAndDevicesPage> {
  late bool _auto;
  bool _busy = false;
  List<MobileFolderBackupEntry> _snapshots = [];
  List<MobileGuardianSummary> _guardians = [];
  List<MobileGuardedVaultSummary> _hosted = [];

  @override
  void initState() {
    super.initState();
    _auto = widget.icloudAutoBackup;
    _reload();
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 2)),
    );
  }

  Future<void> _reload() async {
    try {
      final snapshots = await listFolderBackups();
      final guardians = await listGuardians();
      final hosted = await listGuardedVaults();
      if (!mounted) return;
      setState(() {
        _snapshots = snapshots;
        _guardians = guardians;
        _hosted = hosted;
      });
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _backupNow() async {
    setState(() => _busy = true);
    try {
      await backupFolderNow();
      _snack('Instantané chiffré enregistré dans iCloud Drive.');
      await _reload();
    } catch (err) {
      _snack('Erreur sauvegarde iCloud : $err');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Sauvegarde et appareils', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: _reload,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 36),
          children: [
            const _SectionLabel('Synchronisation'),
            _SettingsGroup(
              children: [
                ListTile(
                  leading: const Icon(Icons.devices_rounded),
                  title: const Text('Appareils connectés et QR'),
                  subtitle: const Text('Synchroniser Mac et iPhone sans serveur'),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: widget.onOpenDevices,
                ),
              ],
            ),
            const _SectionLabel('iCloud Drive'),
            _SettingsGroup(
              children: [
                SwitchListTile.adaptive(
                  secondary: const Icon(Icons.cloud_outlined),
                  title: const Text('Sauvegarde auto iCloud Drive'),
                  subtitle: Text(
                    !widget.icloudAvailable
                        ? 'Activez iCloud Drive dans Réglages iOS.'
                        : (_auto ? 'Activée (5 instantanés chiffrés)' : 'Désactivée'),
                  ),
                  value: _auto,
                  onChanged: (!widget.icloudAvailable || _busy)
                      ? null
                      : (value) async {
                          setState(() => _busy = true);
                          final now = await widget.onToggleIcloud(value);
                          if (!mounted) return;
                          setState(() {
                            _auto = now;
                            _busy = false;
                          });
                          await _reload();
                        },
                ),
                if (_auto)
                  ListTile(
                    leading: const Icon(Icons.backup_rounded),
                    title: const Text('Sauvegarder maintenant'),
                    subtitle: Text(
                      _snapshots.isEmpty ? 'Aucun instantané' : '${_snapshots.length} instantané(s) sur 5',
                    ),
                    enabled: !_busy,
                    onTap: _backupNow,
                  ),
              ],
            ),
            if (_auto && _snapshots.isNotEmpty) ...[
              const SizedBox(height: 10),
              for (final snap in _snapshots.take(5))
                Padding(
                  padding: const EdgeInsets.only(bottom: 6, left: 6, right: 6),
                  child: Row(
                    children: [
                      Icon(Icons.cloud_done_outlined, size: 16, color: scheme.primary),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          snap.fileName,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: const TextStyle(fontSize: 12.5),
                        ),
                      ),
                      const SizedBox(width: 8),
                      Text(
                        '${(snap.sizeBytes.toInt() / 1024).round()} Ko · ${_formatBackupTimestamp(snap.modifiedUnix)}',
                        style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant),
                      ),
                    ],
                  ),
                ),
            ],
            const _SectionLabel('Proches gardiens et fichier hors ligne'),
            _SettingsGroup(
              children: [
                ListTile(
                  leading: const Icon(Icons.cloud_upload_outlined),
                  title: const Text('Exporter une sauvegarde .lvbk'),
                  onTap: widget.onExportLvbk,
                ),
                ListTile(
                  leading: const Icon(Icons.badge_outlined),
                  title: const Text('Copier ma carte d\'identité'),
                  subtitle: const Text('À donner à un proche gardien'),
                  onTap: widget.onCopyIdentityCard,
                ),
                ListTile(
                  leading: const Icon(Icons.shield_outlined),
                  title: const Text('Ajouter un proche gardien'),
                  onTap: () async {
                    await widget.onAddGuardian();
                    await _reload();
                  },
                ),
              ],
            ),
            if (_guardians.isNotEmpty) ...[
              const _SectionLabel('Mes proches gardiens'),
              _SettingsGroup(
                children: [
                  for (final guardian in _guardians)
                    ListTile(
                      leading: const Icon(Icons.person_outline_rounded),
                      title: Text('${guardian.label} (${guardian.deviceName})'),
                      subtitle: Text(
                        guardian.lastPushedUnix != null
                            ? 'Copie déposée (${((guardian.lastBlobBytes ?? BigInt.zero).toInt() / 1024).round()} Ko)'
                            : (guardian.lastError ?? 'En attente du premier dépôt'),
                      ),
                      trailing: TextButton(
                        onPressed: () async {
                          try {
                            await revokeGuardian(endpointId: guardian.endpointId);
                            _snack('Proche gardien révoqué.');
                            await _reload();
                          } catch (err) {
                            _snack(err.toString());
                          }
                        },
                        child: Text('Révoquer', style: TextStyle(color: scheme.error)),
                      ),
                    ),
                  ListTile(
                    leading: const Icon(Icons.refresh_rounded),
                    title: const Text('Mettre les copies à jour'),
                    onTap: () async {
                      try {
                        final updated = await pushToGuardians();
                        _snack('$updated/${_guardians.length} gardien(s) mis à jour.');
                        await _reload();
                      } catch (err) {
                        _snack(err.toString());
                      }
                    },
                  ),
                ],
              ),
            ],
            if (_hosted.isNotEmpty) ...[
              const _SectionLabel('Coffres que j\'héberge'),
              _SettingsGroup(
                children: [
                  for (final vault in _hosted)
                    ListTile(
                      leading: const Icon(Icons.inventory_2_outlined),
                      title: Text(vault.ownerLabel),
                      subtitle: Text('${(vault.sizeBytes.toInt() / 1024).round()} Ko'),
                      trailing: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          TextButton(
                            onPressed: () => widget.onShowGuardianRestoreQr(vault),
                            child: const Text('Aider'),
                          ),
                          IconButton(
                            icon: Icon(Icons.delete_outline_rounded, size: 20, color: scheme.error),
                            onPressed: () async {
                              try {
                                await deleteGuardedVault(ownerEd25519Hex: vault.ownerEd25519Hex);
                                _snack('Sauvegarde hébergée supprimée.');
                                await _reload();
                              } catch (err) {
                                _snack(err.toString());
                              }
                            },
                          ),
                        ],
                      ),
                    ),
                ],
              ),
            ],
          ],
        ),
      ),
    );
  }
}

/// Asks the account's 6-digit two-factor code. Null when cancelled.
Future<String?> _askTwoFactorCode(BuildContext context) =>
    showDialog<String>(context: context, builder: (_) => const _TwoFactorCodeDialog());

class _TwoFactorCodeDialog extends StatefulWidget {
  const _TwoFactorCodeDialog();

  @override
  State<_TwoFactorCodeDialog> createState() => _TwoFactorCodeDialogState();
}

class _TwoFactorCodeDialogState extends State<_TwoFactorCodeDialog> {
  final _controller = TextEditingController();
  bool _incomplete = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() {
    final digits = _controller.text.replaceAll(RegExp(r'\D'), '');
    if (digits.length == 6) {
      Navigator.pop(context, digits);
    } else {
      setState(() => _incomplete = true);
    }
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Ajouter un appareil'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'Le nouvel appareil deviendra administrateur de vos coffres protégés. Saisissez le code 2FA du compte.',
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            autofocus: true,
            keyboardType: TextInputType.number,
            autofillHints: const [AutofillHints.oneTimeCode],
            maxLength: 6,
            decoration: InputDecoration(
              hintText: 'Code à 6 chiffres',
              counterText: '',
              errorText: _incomplete ? 'Saisissez les 6 chiffres.' : null,
            ),
            onSubmitted: (_) => _submit(),
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
        FilledButton(onPressed: _submit, child: const Text('Continuer')),
      ],
    );
  }
}

/// Asks the master password, when the phone has no Face ID, Touch ID or passcode. Null when
/// cancelled.
Future<String?> _askMasterPassword(BuildContext context) =>
    showDialog<String>(context: context, builder: (_) => const _MasterPasswordDialog());

class _MasterPasswordDialog extends StatefulWidget {
  const _MasterPasswordDialog();

  @override
  State<_MasterPasswordDialog> createState() => _MasterPasswordDialogState();
}

class _MasterPasswordDialogState extends State<_MasterPasswordDialog> {
  final _controller = TextEditingController();

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _submit() {
    if (_controller.text.isNotEmpty) Navigator.pop(context, _controller.text);
  }

  @override
  Widget build(BuildContext context) {
    return AlertDialog(
      title: const Text('Mot de passe'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text('Cet appareil n\'a ni Face ID, ni Touch ID, ni code : confirmez avec votre mot de passe.'),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            autofocus: true,
            obscureText: true,
            autofillHints: const [AutofillHints.password],
            decoration: const InputDecoration(hintText: 'Mot de passe'),
            onSubmitted: (_) => _submit(),
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
        FilledButton(onPressed: _submit, child: const Text('Confirmer')),
      ],
    );
  }
}

class _DevicesPage extends StatefulWidget {
  final VoidCallback onDone;

  const _DevicesPage({required this.onDone});

  @override
  State<_DevicesPage> createState() => _DevicesPageState();
}

class _DevicesPageState extends State<_DevicesPage> {
  String _text(String english, String french) =>
      WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr' ? french : english;

  List<MobilePeer> _peers = [];
  String _pairingPayload = '';
  bool _loading = true;

  @override
  void initState() {
    super.initState();
    _reload();
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 2)),
    );
  }

  Future<void> _reload() async {
    try {
      final peers = await listPeers();
      if (!mounted) return;
      setState(() {
        _peers = peers;
        _loading = false;
      });
    } catch (err) {
      if (!mounted) return;
      setState(() => _loading = false);
      _snack(err.toString());
    }
  }

  Future<void> _sync() async {
    try {
      final count = await syncNow();
      _snack('Synchro terminée ($count appareil(s)).');
      await _reload();
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _scan() async {
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        fullscreenDialog: true,
        builder: (_) => const QrScannerScreen(title: 'Scanner un appareil'),
      ),
    );
    if (scanned == null || scanned.trim().isEmpty || !mounted) return;
    try {
      final payload = scanned.trim();
      final preview = await previewDeviceLink(payload: payload);
      final active = (await listAccounts()).singleWhere((account) => account.active);
      if (!mounted) return;
      final approved = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: Text(_text('Link this device?', 'Associer cet appareil ?')),
          content: SingleChildScrollView(child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(active.email.isEmpty ? active.name : active.email),
              Text(preview.name, maxLines: 2, overflow: TextOverflow.ellipsis),
              const SizedBox(height: 12),
              Text(preview.code, style: Theme.of(ctx).textTheme.headlineMedium),
              const SizedBox(height: 12),
              Text(_text('Approve only if the codes match on both devices.',
                  'Autorisez uniquement si les codes sont identiques sur les deux appareils.')),
            ],
          )),
          actions: [
            TextButton(onPressed: () => Navigator.pop(ctx, false), child: Text(_text('Cancel', 'Annuler'))),
            FilledButton(onPressed: () => Navigator.pop(ctx, true), child: Text(_text('Allow', 'Autoriser'))),
          ],
        ),
      );
      if (!mounted || approved != true) return;
      if (preview.request) {
        final proof = await _confirmLink();
        if (!mounted || proof == null) return;
        await authorizeComputer(payload: payload, accountId: active.id,
            totpCode: proof.code, currentPassword: proof.password);
        _snack(_text('Approved. Keep LocalVault open while you finish on the Mac.',
            'Autorisation envoyée. Gardez LocalVault ouvert et terminez sur le Mac.'));
      } else {
        final source = await previewPairingQr(payload: payload);
        if (!mounted) return;
        if (source.accountEmail != null && source.accountEmail!.isNotEmpty &&
            active.email.isNotEmpty && source.accountEmail!.toLowerCase() != active.email.toLowerCase()) {
          _snack(_text('Different account. Use Add account instead.',
              'Compte différent. Utilisez « Ajouter un compte ».'));
          return;
        }
        if (!(await listAccounts()).any((account) => account.active && account.id == active.id) || !mounted) return;
        await acceptPairing(payload: payload);
        _snack(_text('Device linked and synced.', 'Appareil connecté et synchronisé.'));
      }
      if (mounted) await _reload();
    } catch (err) {
      final message = err.toString();
      if (message.contains('LINK_FAILED') || message.contains('INVALID_PAIRING_QR')) {
        _snack(_text('Check Wi-Fi and scan a fresh QR code.', 'Vérifiez le Wi-Fi et scannez un nouveau QR code.'));
      } else {
        _snack(deviceUnlockError(err));
      }
    }
  }

  Future<({String code, String? password})?> _confirmLink() async {
    if (!await accountTotpEnabled()) {
      _snack(_text('Set up two-factor authentication in Security first.',
          'Activez d’abord la double authentification dans Sécurité.'));
      return null;
    }
    if (!mounted) return null;
    final code = await _askTwoFactorCode(context);
    if (!mounted || code == null) return null;
    final presence = await BiometricStore.confirmPresence(
      _text('Confirm the new device', 'Confirmez l’ajout d’un appareil'),
    );
    if (!mounted || presence == PresenceCheck.canceled) return null;
    String? password;
    if (presence == PresenceCheck.unavailable) {
      password = await _askMasterPassword(context);
      if (password == null) return null;
    }
    return (code: code, password: password);
  }

  Future<void> _showQr() async {
    try {
      String? code;
      String? password;
      if (await pairingNeedsTwoFactor()) {
        final proof = await _confirmLink();
        if (!mounted || proof == null) return;
        code = proof.code;
        password = proof.password;
      }
      final pairing = await getPairingPayload(totpCode: code, currentPassword: password);
      if (mounted) setState(() => _pairingPayload = pairing);
    } catch (err) {
      if (mounted) setState(() => _pairingPayload = '');
      _snack(err.toString());
    }
  }

  Future<void> _revoke(MobilePeer peer) async {
    final ok = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Révoquer cet appareil ?'),
        content: Text(
          '« ${peer.deviceName} » sera retiré de la synchro et les clés de vos coffres seront renouvelées.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.pop(ctx, false), child: const Text('Annuler')),
          FilledButton(onPressed: () => Navigator.pop(ctx, true), child: const Text('Révoquer')),
        ],
      ),
    );
    if (ok != true) return;
    try {
      await revokePeer(endpointId: peer.endpointId);
      _snack('Appareil révoqué.');
      await _reload();
    } catch (err) {
      _snack(err.toString());
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Appareils', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: widget.onDone),
          ),
        ],
      ),
      body: RefreshIndicator(
        onRefresh: _reload,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
          children: [
            _SettingsGroup(
              children: [
                ListTile(
                  leading: const Icon(Icons.sync_rounded),
                  title: const Text('Synchroniser maintenant'),
                  onTap: _sync,
                ),
                ListTile(
                  leading: const Icon(Icons.qr_code_scanner_rounded),
                  title: const Text('Scanner un QR code'),
                  onTap: _scan,
                ),
                ListTile(
                  leading: const Icon(Icons.qr_code_2_rounded),
                  title: Text(_pairingPayload.isEmpty ? 'Afficher mon QR code' : 'Nouveau QR code'),
                  onTap: _showQr,
                ),
              ],
            ),
            if (_pairingPayload.isNotEmpty) ...[
              const SizedBox(height: 16),
              Center(
                child: Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(14)),
                  child: QrImageView(data: _pairingPayload, version: QrVersions.auto, size: 190),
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
            const _SectionLabel('Connectés'),
            if (_loading)
              const Padding(
                padding: EdgeInsets.only(top: 12),
                child: Center(child: CircularProgressIndicator()),
              )
            else if (_peers.isEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 6),
                child: Text(
                  'Aucun appareil connecté. Scannez le QR code de votre Mac pour le relier.',
                  style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                ),
              )
            else
              _SettingsGroup(
                children: [
                  for (final peer in _peers)
                    ListTile(
                      leading: const Icon(Icons.phone_iphone_rounded),
                      title: Text(peer.deviceName),
                      trailing: TextButton(
                        onPressed: () => _revoke(peer),
                        child: Text('Révoquer', style: TextStyle(color: scheme.error)),
                      ),
                    ),
                ],
              ),
          ],
        ),
      ),
    );
  }
}

class _GeneratorPage extends StatelessWidget {
  final VoidCallback onDone;

  const _GeneratorPage({required this.onDone});

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);

    return Scaffold(
      backgroundColor: bg,
      appBar: AppBar(
        backgroundColor: bg,
        title: const Text('Générateur', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
        actions: [
          Padding(
            padding: const EdgeInsets.only(right: 12),
            child: _DonePillButton(onPressed: onDone),
          ),
        ],
      ),
      body: PasswordGeneratorSheet(
        standalone: true,
        onCopied: (_) {
          ScaffoldMessenger.of(context).showSnackBar(
            const SnackBar(
              content: Text('Mot de passe copié.'),
              duration: Duration(seconds: 2),
            ),
          );
        },
      ),
    );
  }
}

class _SectionLabel extends StatelessWidget {
  final String label;

  const _SectionLabel(this.label);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 20, 12, 6),
      child: Text(
        label.toUpperCase(),
        style: TextStyle(
          fontSize: 12,
          fontWeight: FontWeight.w600,
          letterSpacing: 0.4,
          color: Theme.of(context).colorScheme.onSurfaceVariant,
        ),
      ),
    );
  }
}

class _Caption extends StatelessWidget {
  final String text;

  const _Caption(this.text);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 2),
      child: Text(
        text,
        style: TextStyle(
          fontSize: 12.5,
          height: 1.35,
          color: Theme.of(context).colorScheme.onSurfaceVariant,
        ),
      ),
    );
  }
}

class _SettingsGroup extends StatelessWidget {
  final List<Widget> children;

  const _SettingsGroup({required this.children});

  @override
  Widget build(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final rows = <Widget>[];
    for (var i = 0; i < children.length; i++) {
      rows.add(children[i]);
      if (i != children.length - 1) {
        rows.add(Divider(
          height: 1,
          indent: 58,
          color: isDark ? Colors.white12 : Colors.black.withValues(alpha: 0.06),
        ));
      }
    }
    return Material(
      color: isDark ? const Color(0xFF1C1E24) : Colors.white,
      borderRadius: BorderRadius.circular(14),
      clipBehavior: Clip.antiAlias,
      child: Column(children: rows),
    );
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

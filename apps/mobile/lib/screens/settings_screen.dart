import 'dart:convert';
import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/add_account_sheet.dart';
import 'package:mobile/screens/onboarding_steps.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:qr_flutter/qr_flutter.dart';

const _kAppVersion = '1.0.3';

class SettingsScreen extends StatefulWidget {
  final String accountName;
  final String accountEmail;
  final String accountColorKey;
  final String biometricLabel;
  final bool biometricSupported;
  final bool biometricEnabled;
  final Future<bool> Function(bool enable) onToggleBiometric;
  final LockPolicy lockPolicy;
  final ValueChanged<LockPolicy> onLockPolicyChanged;
  final bool hasRecovery;
  final Future<bool> Function() onCreateRecovery;
  final VoidCallback onLock;
  final bool autofillSupported;
  final bool autofillEnabled;
  final Future<bool> Function() onAutofillClosed;
  final bool showWebsiteIcons;
  final Future<void> Function(bool value) onShowWebsiteIcons;
  final bool hibpEnabled;
  final Future<void> Function(bool value) onHibpChanged;
  final bool icloudAutoBackup;
  final bool icloudAvailable;
  final Future<bool> Function(bool enable) onToggleIcloud;
  final Future<void> Function() onAddGuardian;
  final Future<void> Function(MobileGuardedVaultSummary vault) onShowGuardianRestoreQr;
  final Future<void> Function() onImport1Pux;
  final Future<void> Function() onImportCxf;

  const SettingsScreen({
    super.key,
    required this.accountName,
    required this.accountEmail,
    required this.accountColorKey,
    required this.biometricLabel,
    required this.biometricSupported,
    required this.biometricEnabled,
    required this.onToggleBiometric,
    required this.lockPolicy,
    required this.onLockPolicyChanged,
    required this.hasRecovery,
    required this.onCreateRecovery,
    required this.onLock,
    required this.autofillSupported,
    required this.autofillEnabled,
    required this.onAutofillClosed,
    required this.showWebsiteIcons,
    required this.onShowWebsiteIcons,
    required this.hibpEnabled,
    required this.onHibpChanged,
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
  late bool _autofillEnabled;
  late bool _showWebsiteIcons;
  late bool _hibpEnabled;
  late bool _icloudAutoBackup;

  @override
  void initState() {
    super.initState();
    _biometricEnabled = widget.biometricEnabled;
    _lockPolicy = widget.lockPolicy;
    _hasRecovery = widget.hasRecovery;
    _autofillEnabled = widget.autofillEnabled;
    _showWebsiteIcons = widget.showWebsiteIcons;
    _hibpEnabled = widget.hibpEnabled;
    _icloudAutoBackup = widget.icloudAutoBackup;
  }

  Future<bool> _toggleIcloud(bool enable) async {
    final now = await widget.onToggleIcloud(enable);
    if (mounted) setState(() => _icloudAutoBackup = now);
    return now;
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 2)),
    );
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
            _snack('Mode de verrouillage enregistré.');
          },
        ),
      ),
    );
  }

  Future<void> _openAutofill() async {
    await Navigator.of(context).push(
      MaterialPageRoute(builder: (_) => const AutofillSetupScreen()),
    );
    final enabled = await widget.onAutofillClosed();
    if (mounted) setState(() => _autofillEnabled = enabled);
  }

  Future<void> _exportCxf() async {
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
      final exported = await exportCxfJson();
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
      _snack(err.toString());
    }
  }

  Future<void> _transferToOtherApp() async {
    try {
      final supported = await CredentialExchangeBridge.canExport();
      if (!supported) {
        _snack('Le transfert direct nécessite iOS 26. Utilisez l\'export .cxf.');
        return;
      }
      final exported = await exportCxfJson();
      final ok = await CredentialExchangeBridge.exportCxfPayload(exported.json);
      if (ok) {
        final passkeyNote = exported.passkeysExported > BigInt.zero
            ? ' (dont ${exported.passkeysExported} clé(s) d\'accès)'
            : '';
        _snack('${exported.itemsExported} élément(s) transféré(s)$passkeyNote.');
      }
    } catch (err) {
      _snack(err.toString());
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

  void _lock() {
    Navigator.of(context).pop();
    widget.onLock();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final lockLabel = _lockPolicy == LockPolicy.strict ? 'Strict, immédiat' : 'Équilibré, 10 minutes';

    return Scaffold(
      appBar: AppBar(
        title: const Text('Réglages', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 8, 16, 36),
        children: [
          _SettingsGroup(
            children: [
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 14),
                child: Row(
                  children: [
                    Container(
                      width: 48,
                      height: 48,
                      decoration: BoxDecoration(
                        color: accountColorFromKey(widget.accountColorKey),
                        borderRadius: BorderRadius.circular(14),
                      ),
                      alignment: Alignment.center,
                      child: Text(
                        widget.accountName.isNotEmpty ? widget.accountName.substring(0, 1).toUpperCase() : 'L',
                        style: const TextStyle(color: Colors.white, fontWeight: FontWeight.w700, fontSize: 20),
                      ),
                    ),
                    const SizedBox(width: 14),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            widget.accountName.isEmpty ? 'LocalVault' : widget.accountName,
                            style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 17),
                          ),
                          const SizedBox(height: 2),
                          Text(
                            widget.accountEmail.isEmpty ? 'Compte local' : widget.accountEmail,
                            style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                          ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const _SectionLabel('Sécurité'),
          _SettingsGroup(
            children: [
              if (widget.biometricSupported)
                SwitchListTile.adaptive(
                  secondary: const Icon(Icons.face_rounded),
                  title: Text('Déverrouillage par ${widget.biometricLabel}'),
                  subtitle: Text(
                    _biometricEnabled
                        ? 'Activé dès que LocalVault se verrouille'
                        : 'Mot de passe maître à chaque ouverture',
                  ),
                  value: _biometricEnabled,
                  onChanged: (value) async {
                    final now = await widget.onToggleBiometric(value);
                    if (mounted) setState(() => _biometricEnabled = now);
                  },
                ),
              ListTile(
                leading: const Icon(Icons.lock_clock_rounded),
                title: const Text('Verrouillage automatique'),
                subtitle: Text(lockLabel),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _openLockPolicy,
              ),
              ListTile(
                leading: const Icon(Icons.vpn_key_outlined),
                title: const Text('Code de récupération'),
                subtitle: Text(_hasRecovery ? 'Actif' : 'Non généré'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () async {
                  final created = await widget.onCreateRecovery();
                  if (created && mounted) setState(() => _hasRecovery = true);
                },
              ),
            ],
          ),
          if (widget.autofillSupported) ...[
            const _SectionLabel('Remplissage automatique'),
            _SettingsGroup(
              children: [
                ListTile(
                  leading: Icon(
                    Icons.password_rounded,
                    color: _autofillEnabled ? Colors.green.shade700 : scheme.primary,
                  ),
                  title: const Text('Mots de passe et passkeys'),
                  subtitle: Text(
                    _autofillEnabled ? 'Activé dans Safari et les apps' : 'À configurer dans Réglages iOS',
                  ),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: _openAutofill,
                ),
              ],
            ),
          ],
          const _SectionLabel('Apparence'),
          _SettingsGroup(
            children: [
              SwitchListTile.adaptive(
                secondary: const Icon(Icons.language_rounded),
                title: const Text('Logos des sites'),
                subtitle: const Text('Logos locaux et initiales colorées, hors ligne'),
                value: _showWebsiteIcons,
                onChanged: (value) async {
                  setState(() => _showWebsiteIcons = value);
                  await widget.onShowWebsiteIcons(value);
                },
              ),
            ],
          ),
          const _SectionLabel('Confidentialité'),
          _SettingsGroup(
            children: [
              SwitchListTile.adaptive(
                secondary: const Icon(Icons.shield_outlined),
                title: const Text('Vérification des fuites'),
                subtitle: const Text(
                  'Compare vos mots de passe à une base de fuites. Désactivé par défaut, rien n\'est envoyé.',
                ),
                value: _hibpEnabled,
                onChanged: (value) async {
                  setState(() => _hibpEnabled = value);
                  await widget.onHibpChanged(value);
                },
              ),
            ],
          ),
          const _SectionLabel('Sauvegarde'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.cloud_outlined),
                title: const Text('Sauvegarde et proches gardiens'),
                subtitle: const Text('iCloud Drive, export .lvbk, copie chiffrée'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () {
                  Navigator.of(context).push(
                    MaterialPageRoute(
                      builder: (_) => _BackupPage(
                        icloudAutoBackup: _icloudAutoBackup,
                        icloudAvailable: widget.icloudAvailable,
                        onToggleIcloud: _toggleIcloud,
                        onAddGuardian: widget.onAddGuardian,
                        onShowGuardianRestoreQr: widget.onShowGuardianRestoreQr,
                        onCopyIdentityCard: _copyIdentityCard,
                      ),
                    ),
                  );
                },
              ),
            ],
          ),
          const _SectionLabel('Appareils'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.devices_rounded),
                title: const Text('Appareils et synchronisation'),
                subtitle: const Text('Mac et iPhone, sans serveur'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () {
                  Navigator.of(context).push(
                    MaterialPageRoute(builder: (_) => const _DevicesPage()),
                  );
                },
              ),
            ],
          ),
          const _SectionLabel('Avancé'),
          _SettingsGroup(
            children: [
              ListTile(
                leading: const Icon(Icons.file_upload_outlined),
                title: const Text('Importer un fichier 1Password'),
                subtitle: const Text('Fichier .1pux'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: widget.onImport1Pux,
              ),
              ListTile(
                leading: const Icon(Icons.key_rounded),
                title: const Text('Importer des passkeys'),
                subtitle: const Text('Fichier .cxf ou transfert depuis une autre app'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: widget.onImportCxf,
              ),
              ListTile(
                leading: const Icon(Icons.key_outlined),
                title: const Text('Exporter en FIDO CXF'),
                subtitle: const Text('Fichier .cxf, mots de passe en clair'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: _exportCxf,
              ),
              if (Platform.isIOS)
                ListTile(
                  leading: const Icon(Icons.swap_horiz_rounded),
                  title: const Text('Transférer vers une autre app'),
                  subtitle: const Text('Transfert direct, iOS 26'),
                  trailing: const Icon(Icons.chevron_right_rounded),
                  onTap: _transferToOtherApp,
                ),
              ListTile(
                leading: const Icon(Icons.password_rounded),
                title: const Text('Générateur de mot de passe'),
                trailing: const Icon(Icons.chevron_right_rounded),
                onTap: () {
                  Navigator.of(context).push(
                    MaterialPageRoute(builder: (_) => const _GeneratorPage()),
                  );
                },
              ),
            ],
          ),
          const _SectionLabel('À propos'),
          _SettingsGroup(
            children: [
              const ListTile(
                leading: Icon(Icons.info_outline_rounded),
                title: Text('LocalVault'),
                subtitle: Text('Version $_kAppVersion · coffre chiffré sur cet appareil'),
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
                onTap: _lock,
              ),
            ],
          ),
        ],
      ),
    );
  }
}

class _DevicesPage extends StatefulWidget {
  const _DevicesPage();

  @override
  State<_DevicesPage> createState() => _DevicesPageState();
}

class _DevicesPageState extends State<_DevicesPage> {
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
      await acceptPairing(payload: scanned.trim());
      _snack('Appareil connecté et synchronisé.');
      await _reload();
    } catch (err) {
      _snack(err.toString());
    }
  }

  Future<void> _showQr() async {
    try {
      final pairing = await getPairingPayload();
      if (mounted) setState(() => _pairingPayload = pairing);
    } catch (err) {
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
      final rotated = await revokePeer(endpointId: peer.endpointId);
      _snack('Appareil révoqué ($rotated coffre(s) renouvelé(s)).');
      await _reload();
    } catch (err) {
      _snack(err.toString());
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      appBar: AppBar(
        title: const Text('Appareils', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
      ),
      body: RefreshIndicator(
        onRefresh: _reload,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
          children: [
            Text(
              'Synchronisez votre Mac et votre iPhone en Wi-Fi, ou à distance via un relais chiffré, sans serveur.',
              style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant, height: 1.35),
            ),
            const SizedBox(height: 14),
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
              Text(
                'Aucun appareil. Scannez le QR de votre Mac pour le relier.',
                style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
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

class _BackupPage extends StatefulWidget {
  final bool icloudAutoBackup;
  final bool icloudAvailable;
  final Future<bool> Function(bool enable) onToggleIcloud;
  final Future<void> Function() onAddGuardian;
  final Future<void> Function(MobileGuardedVaultSummary vault) onShowGuardianRestoreQr;
  final Future<void> Function() onCopyIdentityCard;

  const _BackupPage({
    required this.icloudAutoBackup,
    required this.icloudAvailable,
    required this.onToggleIcloud,
    required this.onAddGuardian,
    required this.onShowGuardianRestoreQr,
    required this.onCopyIdentityCard,
  });

  @override
  State<_BackupPage> createState() => _BackupPageState();
}

class _BackupPageState extends State<_BackupPage> {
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

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      appBar: AppBar(
        title: const Text('Sauvegarde', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
      ),
      body: RefreshIndicator(
        onRefresh: _reload,
        child: ListView(
          padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
          children: [
            Text(
              'Cinq instantanés chiffrés tournent dans iCloud Drive. Un proche gardien ne reçoit qu\'une copie illisible.',
              style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant, height: 1.35),
            ),
            const SizedBox(height: 14),
            _SettingsGroup(
              children: [
                SwitchListTile.adaptive(
                  secondary: const Icon(Icons.cloud_outlined),
                  title: const Text('Sauvegarde auto iCloud Drive'),
                  subtitle: Text(
                    !widget.icloudAvailable
                        ? 'Activez iCloud Drive dans Réglages iOS.'
                        : (_auto ? 'Activée' : 'Désactivée'),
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
                      _snapshots.isEmpty
                          ? 'Aucun instantané'
                          : '${_snapshots.length} instantané(s) sur 5',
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
                  padding: const EdgeInsets.only(bottom: 6, left: 4, right: 4),
                  child: Row(
                    children: [
                      Icon(Icons.cloud_done_outlined, size: 16, color: scheme.primary),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(snap.fileName, maxLines: 1, overflow: TextOverflow.ellipsis, style: const TextStyle(fontSize: 12.5)),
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
            const SizedBox(height: 14),
            _SettingsGroup(
              children: [
                ListTile(
                  leading: const Icon(Icons.cloud_upload_outlined),
                  title: const Text('Exporter une sauvegarde .lvbk'),
                  subtitle: const Text('Fichier chiffré, à garder hors ligne'),
                  onTap: _exportLvbk,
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

class _GeneratorPage extends StatefulWidget {
  const _GeneratorPage();

  @override
  State<_GeneratorPage> createState() => _GeneratorPageState();
}

class _GeneratorPageState extends State<_GeneratorPage> {
  int _length = 20;
  bool _digits = true;
  bool _symbols = true;
  String _password = '';

  @override
  void initState() {
    super.initState();
    _regenerate();
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 2)),
    );
  }

  Future<void> _regenerate() async {
    try {
      final password = await generatePassword(
        length: BigInt.from(_length),
        digits: _digits,
        symbols: _symbols,
      );
      if (mounted) setState(() => _password = password);
    } catch (err) {
      _snack('Erreur générateur : $err');
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      appBar: AppBar(
        title: const Text('Générateur', style: TextStyle(fontWeight: FontWeight.w700)),
        centerTitle: true,
      ),
      body: ListView(
        padding: const EdgeInsets.fromLTRB(16, 12, 16, 32),
        children: [
          Container(
            width: double.infinity,
            padding: const EdgeInsets.all(16),
            decoration: BoxDecoration(
              color: scheme.surfaceContainerHighest.withValues(alpha: 0.45),
              borderRadius: BorderRadius.circular(14),
            ),
            child: _password.isEmpty
                ? const SizedBox(
                    height: 22,
                    width: 22,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : SelectableText(
                    _password,
                    style: const TextStyle(fontFamily: 'monospace', fontSize: 16, fontWeight: FontWeight.w600),
                  ),
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Text('Longueur : $_length', style: const TextStyle(fontSize: 13)),
              Expanded(
                child: Slider(
                  value: _length.toDouble(),
                  min: 12,
                  max: 40,
                  divisions: 28,
                  onChanged: (value) {
                    setState(() => _length = value.round());
                    _regenerate();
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
                  value: _digits,
                  onChanged: (value) {
                    setState(() => _digits = value ?? true);
                    _regenerate();
                  },
                ),
              ),
              Expanded(
                child: CheckboxListTile(
                  dense: true,
                  contentPadding: EdgeInsets.zero,
                  title: const Text('Symboles', style: TextStyle(fontSize: 13)),
                  value: _symbols,
                  onChanged: (value) {
                    setState(() => _symbols = value ?? true);
                    _regenerate();
                  },
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Row(
            children: [
              Expanded(
                child: OutlinedButton.icon(
                  onPressed: _regenerate,
                  icon: const Icon(Icons.refresh_rounded, size: 18),
                  label: const Text('Régénérer'),
                ),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: FilledButton.icon(
                  onPressed: _password.isEmpty
                      ? null
                      : () {
                          Clipboard.setData(ClipboardData(text: _password));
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
    );
  }
}

class _SectionLabel extends StatelessWidget {
  final String label;

  const _SectionLabel(this.label);

  @override
  Widget build(BuildContext context) {
    return Padding(
      padding: const EdgeInsets.fromLTRB(16, 20, 16, 6),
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
          indent: 56,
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

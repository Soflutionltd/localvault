import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';

enum _OnboardingMode { choose, link, create }

class GateScreen extends StatefulWidget {
  final String vaultPath;
  final VoidCallback onUnlocked;

  const GateScreen({
    super.key,
    required this.vaultPath,
    required this.onUnlocked,
  });

  @override
  State<GateScreen> createState() => _GateScreenState();
}

class _GateScreenState extends State<GateScreen> {
  final _passwordCtrl = TextEditingController();
  final _confirmCtrl = TextEditingController();
  final _recoveryCtrl = TextEditingController();

  bool _loading = true;
  bool _busy = false;
  bool _exists = false;
  bool _hasRecovery = false;
  bool _biometricAvailable = false;
  bool _biometricSaved = false;
  bool _enableBiometric = true;
  bool _recoveryMode = false;
  bool _obscure = true;
  String? _error;
  String? _busyMessage;

  _OnboardingMode _onboardingMode = _OnboardingMode.choose;
  String? _pairingPayload;
  MobilePairingPreview? _pairingPreview;

  @override
  void initState() {
    super.initState();
    _bootstrap();
  }

  @override
  void dispose() {
    _passwordCtrl.dispose();
    _confirmCtrl.dispose();
    _recoveryCtrl.dispose();
    super.dispose();
  }

  Future<void> _bootstrap() async {
    final exists = await vaultExists(path: widget.vaultPath);
    final hasRec = exists ? await hasRecoveryCodeOnDisk(path: widget.vaultPath) : false;
    final bioAvail = await BiometricStore.canUseBiometrics();
    final bioSaved = exists && bioAvail ? await BiometricStore.hasSavedSecret() : false;
    if (!mounted) return;
    setState(() {
      _exists = exists;
      _hasRecovery = hasRec;
      _biometricAvailable = bioAvail;
      _biometricSaved = bioSaved;
      _enableBiometric = bioAvail;
      _loading = false;
    });
  }

  Future<void> _openQrScanner() async {
    setState(() => _error = null);
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        builder: (_) => const QrScannerScreen(),
      ),
    );
    if (!mounted || scanned == null || scanned.trim().isEmpty) return;
    await _inspectPairingPayload(scanned.trim());
  }

  Future<void> _openPasteCodeDialog() async {
    setState(() => _error = null);
    final textCtrl = TextEditingController();
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    if (clip?.text != null && clip!.text!.trim().startsWith('{')) {
      textCtrl.text = clip.text!.trim();
    }
    if (!mounted) {
      textCtrl.dispose();
      return;
    }
    final raw = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Code de connexion'),
        content: TextField(
          controller: textCtrl,
          maxLines: 5,
          autocorrect: false,
          decoration: const InputDecoration(
            labelText: 'Collez le code depuis LocalVault sur votre Mac',
            hintText: '{"endpoint_id": ...}',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Annuler'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(textCtrl.text.trim()),
            child: const Text('Continuer'),
          ),
        ],
      ),
    );
    textCtrl.dispose();
    if (!mounted || raw == null || raw.isEmpty) return;
    await _inspectPairingPayload(raw);
  }

  Future<void> _inspectPairingPayload(String raw) async {
    setState(() {
      _busy = true;
      _busyMessage = 'Vérification du QR code…';
      _error = null;
    });
    try {
      final preview = await previewPairingQr(payload: raw);
      if (!mounted) return;
      setState(() {
        _pairingPayload = raw;
        _pairingPreview = preview;
        _onboardingMode = _OnboardingMode.link;
        _passwordCtrl.clear();
        _confirmCtrl.clear();
      });
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _busyMessage = null;
        });
      }
    }
  }

  Future<void> _submitLinkDevice() async {
    final payload = _pairingPayload;
    if (payload == null) return;
    final password = _passwordCtrl.text;
    if (password.length < 10) {
      setState(() => _error = 'Utilisez au moins 10 caractères (ex. votre mot de passe maître du Mac).');
      return;
    }
    if (password != _confirmCtrl.text) {
      setState(() => _error = 'Les deux mots de passe ne correspondent pas.');
      return;
    }
    setState(() {
      _busy = true;
      _busyMessage = 'Connexion à ${_pairingPreview?.deviceName ?? 'votre appareil'} et récupération des coffres…';
      _error = null;
    });
    try {
      await linkDeviceFromQr(
        path: widget.vaultPath,
        password: password,
        deviceName: BiometricStore.deviceDisplayName(),
        qrPayload: payload,
      );
      if (_biometricAvailable && _enableBiometric) {
        await BiometricStore.saveSecret(password);
      }
      _passwordCtrl.clear();
      _confirmCtrl.clear();
      if (mounted) widget.onUnlocked();
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _busyMessage = null;
        });
      }
    }
  }

  Future<void> _submitPassword() async {
    final password = _passwordCtrl.text;
    if (password.isEmpty) {
      setState(() => _error = 'Saisissez votre mot de passe maître.');
      return;
    }
    if (!_exists) {
      if (password.length < 10) {
        setState(() => _error = 'Utilisez au moins 10 caractères pour votre mot de passe maître.');
        return;
      }
      if (password != _confirmCtrl.text) {
        setState(() => _error = 'Les deux mots de passe ne correspondent pas.');
        return;
      }
    }

    setState(() {
      _busy = true;
      _busyMessage = null;
      _error = null;
    });

    try {
      await unlockOrCreate(
        path: widget.vaultPath,
        password: password,
        deviceName: BiometricStore.deviceDisplayName(),
        create: !_exists,
      );
      if (_biometricAvailable && _enableBiometric) {
        await BiometricStore.saveSecret(password);
      }
      _passwordCtrl.clear();
      _confirmCtrl.clear();
      if (mounted) widget.onUnlocked();
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _unlockBiometric() async {
    setState(() {
      _busy = true;
      _busyMessage = null;
      _error = null;
    });
    try {
      final secret = await BiometricStore.authenticateAndReadSecret();
      if (secret == null || secret.isEmpty) {
        if (mounted) setState(() => _busy = false);
        return;
      }
      await unlockOrCreate(
        path: widget.vaultPath,
        password: secret,
        deviceName: BiometricStore.deviceDisplayName(),
        create: false,
      );
      if (mounted) widget.onUnlocked();
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _submitRecovery() async {
    final code = _recoveryCtrl.text.trim();
    final newPw = _passwordCtrl.text;
    if (code.isEmpty || newPw.length < 10) {
      setState(() => _error = 'Saisissez le code LV-… et un nouveau mot de passe d\'au moins 10 caractères.');
      return;
    }
    if (newPw != _confirmCtrl.text) {
      setState(() => _error = 'Les deux nouveaux mots de passe ne correspondent pas.');
      return;
    }
    setState(() {
      _busy = true;
      _busyMessage = null;
      _error = null;
    });
    try {
      await recoverWithCode(
        path: widget.vaultPath,
        recoveryCode: code,
        newPassword: newPw,
        deviceName: BiometricStore.deviceDisplayName(),
      );
      if (_biometricAvailable && _enableBiometric) {
        await BiometricStore.saveSecret(newPw);
      }
      _recoveryCtrl.clear();
      _passwordCtrl.clear();
      _confirmCtrl.clear();
      if (mounted) widget.onUnlocked();
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  String _cleanError(Object err) {
    final raw = err.toString().trim();
    if (raw.startsWith('AnyhowException(') && raw.endsWith(')')) {
      return raw.substring('AnyhowException('.length, raw.length - 1).trim();
    }
    return raw;
  }

  Widget _buildOnboardingChoose(ColorScheme scheme) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Card(
          child: Padding(
            padding: const EdgeInsets.all(20),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  'Se connecter à votre coffre',
                  style: Theme.of(context).textTheme.titleMedium?.copyWith(fontWeight: FontWeight.w700),
                ),
                const SizedBox(height: 6),
                Text(
                  'Ouvrez LocalVault sur votre Mac > Réglages > Général > Afficher le QR code de connexion (sur le même Wi-Fi).',
                  style: TextStyle(fontSize: 13.5, color: scheme.onSurfaceVariant, height: 1.35),
                ),
                if (_error != null) ...[
                  const SizedBox(height: 12),
                  Text(_error!, style: TextStyle(color: scheme.error, fontSize: 13)),
                ],
                const SizedBox(height: 16),
                FilledButton.icon(
                  onPressed: _busy ? null : _openQrScanner,
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 14),
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
                  ),
                  icon: const Icon(Icons.qr_code_scanner_rounded),
                  label: const Text('Scanner le QR code', style: TextStyle(fontWeight: FontWeight.w600)),
                ),
                const SizedBox(height: 10),
                OutlinedButton.icon(
                  onPressed: _busy ? null : _openPasteCodeDialog,
                  style: OutlinedButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 13),
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
                  ),
                  icon: const Icon(Icons.paste_rounded, size: 18),
                  label: const Text('Coller un code de connexion'),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 14),
        TextButton(
          onPressed: _busy
              ? null
              : () => setState(() {
                    _onboardingMode = _OnboardingMode.create;
                    _error = null;
                  }),
          child: const Text('Première utilisation ? Créer un nouveau coffre'),
        ),
      ],
    );
  }

  Widget _buildOnboardingLink(ColorScheme scheme) {
    final deviceName = _pairingPreview?.deviceName ?? 'Votre appareil';
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Card(
          child: Padding(
            padding: const EdgeInsets.all(18),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                  decoration: BoxDecoration(
                    color: scheme.primary.withValues(alpha: 0.1),
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Row(
                    children: [
                      Icon(Icons.laptop_mac_rounded, color: scheme.primary, size: 22),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            const Text(
                              'Appareil prêt à se connecter',
                              style: TextStyle(fontSize: 12, fontWeight: FontWeight.w500),
                            ),
                            Text(
                              deviceName,
                              style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w700),
                            ),
                          ],
                        ),
                      ),
                      TextButton(
                        onPressed: _busy ? null : _openQrScanner,
                        child: const Text('Rescanner'),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 14),
                Text(
                  'Choisissez le mot de passe maître qui protégera votre coffre sur cet appareil (vous pouvez utiliser le même que sur votre Mac).',
                  style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: _passwordCtrl,
                  obscureText: _obscure,
                  decoration: InputDecoration(
                    labelText: 'Mot de passe maître',
                    suffixIcon: IconButton(
                      icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                      onPressed: () => setState(() => _obscure = !_obscure),
                    ),
                  ),
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: _confirmCtrl,
                  obscureText: _obscure,
                  decoration: const InputDecoration(
                    labelText: 'Confirmer le mot de passe maître',
                  ),
                  onSubmitted: (_) => _submitLinkDevice(),
                ),
                if (_biometricAvailable) ...[
                  const SizedBox(height: 8),
                  SwitchListTile.adaptive(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Activer Face ID / Biométrie', style: TextStyle(fontSize: 14)),
                    value: _enableBiometric,
                    onChanged: _busy ? null : (val) => setState(() => _enableBiometric = val),
                  ),
                ],
                if (_busyMessage != null) ...[
                  const SizedBox(height: 8),
                  Text(_busyMessage!, style: TextStyle(fontSize: 12.5, color: scheme.primary)),
                ],
                if (_error != null) ...[
                  const SizedBox(height: 8),
                  Text(_error!, style: TextStyle(color: scheme.error, fontSize: 13)),
                ],
                const SizedBox(height: 14),
                FilledButton.icon(
                  onPressed: _busy ? null : _submitLinkDevice,
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 14),
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
                  ),
                  icon: _busy
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                        )
                      : const Icon(Icons.sync_rounded),
                  label: Text(
                    _busy ? 'Synchronisation…' : 'Connecter et récupérer mes coffres',
                    style: const TextStyle(fontWeight: FontWeight.w600),
                  ),
                ),
              ],
            ),
          ),
        ),
        const SizedBox(height: 10),
        TextButton(
          onPressed: _busy
              ? null
              : () => setState(() {
                    _onboardingMode = _OnboardingMode.choose;
                    _error = null;
                  }),
          child: const Text('Retour'),
        ),
      ],
    );
  }

  Widget _buildVaultForm(ColorScheme scheme) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Card(
          child: Padding(
            padding: const EdgeInsets.all(18),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                if (_recoveryMode) ...[
                  TextField(
                    controller: _recoveryCtrl,
                    decoration: const InputDecoration(
                      labelText: 'Code de récupération',
                      hintText: 'LV-XXXX-XXXX-…',
                    ),
                    autocorrect: false,
                  ),
                  const SizedBox(height: 12),
                ],
                TextField(
                  controller: _passwordCtrl,
                  obscureText: _obscure,
                  decoration: InputDecoration(
                    labelText: _recoveryMode
                        ? 'Nouveau mot de passe maître'
                        : 'Mot de passe maître',
                    suffixIcon: IconButton(
                      icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                      onPressed: () => setState(() => _obscure = !_obscure),
                    ),
                  ),
                  onSubmitted: (_) => _recoveryMode ? _submitRecovery() : _submitPassword(),
                ),
                if (!_exists || _recoveryMode) ...[
                  const SizedBox(height: 12),
                  TextField(
                    controller: _confirmCtrl,
                    obscureText: _obscure,
                    decoration: InputDecoration(
                      labelText: _recoveryMode
                          ? 'Confirmer le nouveau mot de passe'
                          : 'Confirmer le mot de passe maître',
                    ),
                    onSubmitted: (_) => _recoveryMode ? _submitRecovery() : _submitPassword(),
                  ),
                ],
                if (_biometricAvailable) ...[
                  const SizedBox(height: 8),
                  SwitchListTile.adaptive(
                    contentPadding: EdgeInsets.zero,
                    title: const Text('Activer Face ID / Biométrie', style: TextStyle(fontSize: 14)),
                    value: _enableBiometric,
                    onChanged: _busy ? null : (val) => setState(() => _enableBiometric = val),
                  ),
                ],
                if (_error != null) ...[
                  const SizedBox(height: 8),
                  Text(
                    _error!,
                    style: TextStyle(color: scheme.error, fontSize: 13),
                  ),
                ],
                const SizedBox(height: 14),
                FilledButton(
                  onPressed: _busy
                      ? null
                      : (_recoveryMode ? _submitRecovery : _submitPassword),
                  style: FilledButton.styleFrom(
                    padding: const EdgeInsets.symmetric(vertical: 14),
                    shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
                  ),
                  child: _busy
                      ? const SizedBox(
                          width: 18,
                          height: 18,
                          child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                        )
                      : Text(
                          _recoveryMode
                              ? 'Récupérer le coffre'
                              : _exists
                                  ? 'Déverrouiller'
                                  : 'Créer mon coffre',
                          style: const TextStyle(fontWeight: FontWeight.w600),
                        ),
                ),
                if (_exists && _biometricSaved && !_recoveryMode) ...[
                  const SizedBox(height: 10),
                  OutlinedButton.icon(
                    onPressed: _busy ? null : _unlockBiometric,
                    icon: const Icon(Icons.fingerprint_rounded),
                    label: const Text('Déverrouiller avec Face ID / Biométrie'),
                    style: OutlinedButton.styleFrom(
                      padding: const EdgeInsets.symmetric(vertical: 13),
                      shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(12)),
                    ),
                  ),
                ],
              ],
            ),
          ),
        ),
        if (!_exists) ...[
          const SizedBox(height: 10),
          TextButton.icon(
            onPressed: _busy
                ? null
                : () => setState(() {
                      _onboardingMode = _OnboardingMode.choose;
                      _error = null;
                    }),
            icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
            label: const Text('Déjà sur Mac ? Connecter avec un QR code'),
          ),
        ],
        if (_exists && _hasRecovery) ...[
          const SizedBox(height: 12),
          TextButton(
            onPressed: _busy
                ? null
                : () => setState(() {
                      _recoveryMode = !_recoveryMode;
                      _error = null;
                    }),
            child: Text(
              _recoveryMode
                  ? 'Revenir au mot de passe maître'
                  : 'Mot de passe oublié ? Utiliser un code de récupération',
            ),
          ),
        ],
      ],
    );
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    if (_loading) {
      return const Scaffold(body: Center(child: CircularProgressIndicator()));
    }

    final subtitle = _recoveryMode
        ? 'Réinitialisez votre mot de passe maître grâce à votre code de récupération.'
        : _exists
            ? 'Chiffrement local Rust · zéro cloud'
            : _onboardingMode == _OnboardingMode.choose
                ? 'Connectez votre coffre Mac par QR code ou créez un nouveau coffre local.'
                : _onboardingMode == _OnboardingMode.link
                    ? 'Synchronisation chiffrée directe en Wi-Fi local.'
                    : 'Créez un nouveau coffre chiffré local sur cet appareil.';

    return Scaffold(
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.all(24),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 400),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Center(
                    child: Container(
                      width: 68,
                      height: 68,
                      decoration: BoxDecoration(
                        color: scheme.primary.withValues(alpha: 0.14),
                        borderRadius: BorderRadius.circular(18),
                      ),
                      child: Icon(Icons.shield_rounded, size: 36, color: scheme.primary),
                    ),
                  ),
                  const SizedBox(height: 16),
                  Text(
                    'LocalVault',
                    textAlign: TextAlign.center,
                    style: Theme.of(context).textTheme.headlineMedium?.copyWith(fontWeight: FontWeight.w700),
                  ),
                  const SizedBox(height: 6),
                  Text(
                    subtitle,
                    textAlign: TextAlign.center,
                    style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: 24),
                  if (!_exists && _onboardingMode == _OnboardingMode.choose)
                    _buildOnboardingChoose(scheme)
                  else if (!_exists && _onboardingMode == _OnboardingMode.link)
                    _buildOnboardingLink(scheme)
                  else
                    _buildVaultForm(scheme),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

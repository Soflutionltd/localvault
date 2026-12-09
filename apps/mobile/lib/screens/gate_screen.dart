import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';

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

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    if (_loading) {
      return const Scaffold(body: Center(child: CircularProgressIndicator()));
    }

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
                    _recoveryMode
                        ? 'Réinitialisez votre mot de passe maître grâce à votre code de récupération.'
                        : _exists
                            ? 'Chiffrement local Rust · zéro cloud'
                            : 'Créez votre coffre chiffré local sur cet appareil.',
                    textAlign: TextAlign.center,
                    style: Theme.of(context).textTheme.bodyMedium?.copyWith(
                          color: scheme.onSurfaceVariant,
                        ),
                  ),
                  const SizedBox(height: 28),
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
              ),
            ),
          ),
        ),
      ),
    );
  }
}

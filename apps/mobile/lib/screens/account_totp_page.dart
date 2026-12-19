import 'dart:async';

import 'package:mobile/services/biometric_store.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:qr_flutter/qr_flutter.dart';

/// Links the account to an authenticator app. [mandatory]: shown after unlocking an account that
/// has no code yet, and it cannot be closed. [replacing]: moves an existing code to another app.
class AccountTotpPage extends StatefulWidget {
  final bool mandatory;
  final bool replacing;

  final bool freshAccount;

  const AccountTotpPage({super.key, this.mandatory = false, this.replacing = false, this.freshAccount = false});

  @override
  State<AccountTotpPage> createState() => _AccountTotpPageState();
}

class _AccountTotpPageState extends State<AccountTotpPage> {
  final _password = TextEditingController();
  final _currentCode = TextEditingController();
  final _code = TextEditingController();
  MobileTotpSetup? _setup;
  MobileTotpContext? _context;
  String _error = '';
  String _setupError = '';
  String _contextError = '';
  bool _closed = false;
  bool _busy = false;
  bool _searching = false;

  bool _requestedSetup = false;
  bool _synced = false;
  bool _checking = false;
  Timer? _watch;
  static const _searchTimeout = Duration(seconds: 20);

  String _text(String english, String french) =>
      WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr' ? french : english;

  @override
  void initState() {
    super.initState();
    unawaited(_loadContext());
  }

  Future<void> _loadContext() async {
    if (_contextError.isNotEmpty) setState(() => _contextError = '');
    try {
      final account = await accountTotpContext();
      if (!mounted) return;
      setState(() => _context = account);
      if (widget.replacing) {
        await _begin();
        return;
      }
      // A late background sync may deliver only the guard, with no item revision.
      _watch ??= Timer.periodic(const Duration(seconds: 3), (_) => _checkLateSync());
      if (widget.freshAccount && account.canCreate && account.otherDevices == 0 &&
          !await accountTotpEnabled() && mounted && !_closed && !_synced) {
        setState(() => _requestedSetup = true);
        await _begin();
        return;
      }
      // Older phones can prove a previous pairing from the signed personal vault.
      if (!account.canCreate && (account.otherDevices == 0 || await accountTotpEnabled())) {
        await _refreshProtection();
        if (mounted && !_closed && ModalRoute.of(context)?.isCurrent == true &&
            (_synced || (_context?.otherDevices == 0 && _context?.canCreate == false))) {
          await _verifyExisting(linked: !_synced);
        }
      } else {
        await _syncFirst();
      }
    } catch (err) {
      if (mounted) setState(() => _contextError = deviceUnlockError(err));
    }
  }

  bool get _mustFetchFirst => !widget.replacing && (!_requestedSetup || _synced);

  Future<void> _checkLateSync() async {
    if (_checking || _busy || _closed ||
        ModalRoute.of(context)?.isCurrent != true) {
      return;
    }
    _checking = true;
    try {
      await _refreshProtection();
    } catch (err) {
      if (mounted && !_closed) setState(() => _error = deviceUnlockError(err));
    } finally {
      _checking = false;
    }
  }

  Future<void> _refreshProtection() async {
    final account = await accountTotpContext();
    final enabled = await accountTotpEnabled();
    if (!mounted || _closed || _busy ||
        ModalRoute.of(context)?.isCurrent != true) {
      return;
    }
    if (enabled) {
      final ready = await accountTotpReady();
      if (!mounted || _closed || _busy || ModalRoute.of(context)?.isCurrent != true) return;
      if (ready) {
        _close();
      } else if (!_synced) {
        _showSynced();
      }
      return;
    }
    if (_synced || account != _context) {
      if (!account.canCreate) {
        _password.clear();
        _code.clear();
        _setup = null;
        _requestedSetup = false;
      }
      setState(() {
        _context = account;
        _synced = false;
        _error = '';
      });
    }
  }

  void _showSynced() {
    if (!mounted || _closed) return;
    _password.clear();
    _code.clear();
    setState(() {
      _setup = null;
      _synced = true;
      _error = '';
    });
  }

  @override
  void dispose() {
    _watch?.cancel();
    _password.dispose();
    _currentCode.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _begin() async {
    if (mounted && _setupError.isNotEmpty) setState(() => _setupError = '');
    try {
      final setup = await beginAccountTotp();
      if (mounted && !_synced) setState(() => _setup = setup);
    } catch (err) {
      if (mounted) setState(() => _setupError = err.toString());
    }
  }

  /// Closes the page once, whichever of the searches finds the account's code first.
  void _close() {
    if (_closed || !mounted) return;
    _closed = true;
    Navigator.of(context).pop(true);
  }

  Future<void> _syncFirst() async {
    if (_searching || _busy || _closed) return;
    setState(() {
      _searching = true;
      _error = '';
    });
    try {
      if (!await accountTotpEnabled()) await syncNow().timeout(_searchTimeout);
      if (mounted && !_closed && !_busy) await _refreshProtection();
    } on TimeoutException {
      if (mounted && !_closed && !_busy && !_synced && _context?.otherDevices != 0) {
        setState(() => _error = _text(
          'No response yet. Check the connection on both devices and try again.',
          'Aucune réponse. Vérifiez la connexion des deux appareils et réessayez.',
        ));
      }
    } catch (err) {
      if (mounted && !_closed && !_busy && !_synced) {
        setState(() => _error = deviceUnlockError(err));
      }
    } finally {
      if (mounted) setState(() => _searching = false);
    }
  }

  Future<void> _verifyExisting({bool scan = false, bool linked = false}) async {
    if (_busy || _closed) return;
    setState(() {
      _busy = true;
      _error = '';
    });
    try {
      String? qr;
      String? recoveryId;
      if (linked && !await accountTotpEnabled()) {
        try {
          recoveryId = await prepareLinkedTotp().timeout(const Duration(seconds: 10));
        } catch (err) {
          // A normal sync may have supplied the factor during the lookup.
          if (!await accountTotpEnabled()) rethrow;
        }
      }
      if (!mounted || ModalRoute.of(context)?.isCurrent != true) return;
      if (scan && !await accountTotpEnabled()) {
        if (!mounted) return;
        qr = await Navigator.of(context).push<String>(MaterialPageRoute(
          fullscreenDialog: true,
          builder: (_) => QrScannerScreen(
            cameraOnly: true,
            title: _text('Scan QR code', 'Scanner le QR'),
            stepOne: _text(
              'On your Mac, click your account in LocalVault and choose “Set up another device…”.',
              'Sur le Mac, cliquez sur votre compte dans LocalVault, puis sur « Configurer un autre appareil… ».',
            ),
            stepTwo: _text(
              'Scan it here. Never scan an authenticator setup code or a code sent by someone else.',
              'Scannez-le ici. Ne scannez ni un QR de configuration 2FA ni un code envoyé par un tiers.',
            ),
          ),
        ));
        if (!mounted || qr == null || qr.isEmpty) return;
      }
      if (!mounted) return;
      if (await accountTotpReady()) {
        if (mounted) _close();
        return;
      }
      if (!mounted || _closed || ModalRoute.of(context)?.isCurrent != true) return;
      final confirmed = await verifyDeviceCode(context, (code) async {
        // A linked proof is consumed on each attempt, even for an invalid code.
        if (linked && recoveryId == null && !await accountTotpEnabled()) {
          recoveryId = await prepareLinkedTotp().timeout(const Duration(seconds: 10));
        }
        final proof = recoveryId;
        recoveryId = null;
        await confirmSyncedTotp(code: code, pairingQr: qr, recoveryId: proof);
      });
      if (confirmed && mounted && await accountTotpReady()) _close();
    } catch (err) {
      if (!mounted) return;
      final message = err is TimeoutException ? 'SYNC_FAILED' : deviceUnlockError(err);
      setState(() => _error = switch (message) {
        'RECOVERY_EXPIRED' => _text('Verification timed out. Try again.', 'Le délai de vérification a expiré. Réessayez.'),
        'INVALID_PAIRING_QR' => _text('Invalid or expired pairing QR code.', 'QR d’appairage invalide ou expiré.'),
        'NOT_LINKED' => _text(
          'Could not verify the previous link and two-factor setup. Check the Mac and account.',
          'Impossible de vérifier le lien antérieur et la double authentification. Vérifiez le Mac et le compte.',
        ),
        'SYNC_FAILED' => _text(
          'No response. Check the connection on both devices and make sure the same account is open in LocalVault. Then try again.',
          'Aucune réponse. Vérifiez la connexion des deux appareils et assurez-vous que le même compte est ouvert dans LocalVault. Puis réessayez.',
        ),
        'PROTECTION_UNAVAILABLE' => _text(
          'Could not verify the two-factor settings for this account. Check that both devices are up to date.',
          'Impossible de vérifier les réglages de double authentification de ce compte. Vérifiez que les deux appareils sont à jour.',
        ),
        'SESSION_CHANGED' => _text('The account changed. Unlock it again.', 'Le compte a changé. Déverrouillez-le à nouveau.'),
        _ => message,
      });
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _confirmOtherDevicesGone() async {
    if (_context?.canCreate != true) return;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: Text(_text('Set up a new code?', 'Configurer un nouveau code ?')),
        content: Text(_text(
          'This may replace your code on other devices. If you already have a code, cancel and recover it instead.',
          'Cette opération peut remplacer votre code sur vos autres appareils. Si vous avez déjà un code, annulez et récupérez-le.',
        )),
        actions: [
          TextButton(onPressed: () => Navigator.of(dialogContext).pop(false), child: Text(_text('Cancel', 'Annuler'))),
          FilledButton(onPressed: () => Navigator.of(dialogContext).pop(true), child: Text(_text('Create a new code', 'Créer un nouveau code'))),
        ],
      ),
    );
    if (confirmed != true || !mounted || _synced) return;
    try {
      if (await accountTotpEnabled()) {
        _showSynced();
        return;
      }
      if (!mounted || _synced) return;
      setState(() => _requestedSetup = true);
      await _begin();
    } catch (err) {
      if (mounted) setState(() => _error = deviceUnlockError(err));
    }
  }

  Future<void> _confirm() async {
    final setup = _setup;
    if (setup == null || _busy || _mustFetchFirst) return;
    final digits = _code.text.replaceAll(RegExp(r'\D'), '');
    final currentDigits = _currentCode.text.replaceAll(RegExp(r'\D'), '');
    if (_password.text.isEmpty) {
      setState(() => _error = _text('Enter your password.', 'Saisissez votre mot de passe.'));
      return;
    }
    if (widget.replacing && currentDigits.length != 6) {
      setState(() => _error = _text('Enter the 6-digit code from your previous app.', 'Saisissez le code à 6 chiffres de l’ancienne application.'));
      return;
    }
    if (digits.length != 6) {
      setState(() => _error = _text('Enter the 6-digit code from your app.', 'Saisissez le code à 6 chiffres de votre application.'));
      return;
    }
    setState(() {
      _busy = true;
      _error = '';
    });
    try {
      if (widget.replacing) {
        await replaceAccountTotp(
          currentPassword: _password.text,
          currentCode: currentDigits,
          secret: setup.secret,
          code: digits,
        );
      } else {
        // Another device may already hold the account's code: fetch it first, never replace it.
        try {
          await syncNow().timeout(_searchTimeout);
        } catch (_) {
          // Offline or no answer: enabling goes on; a code this phone already holds is still
          // never replaced.
        }
        if (await accountTotpEnabled()) {
          _showSynced();
          if (mounted) setState(() => _busy = false);
          return;
        }
        await enableAccountTotp(currentPassword: _password.text, secret: setup.secret, code: digits);
      }
      _close();
    } catch (err) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = switch (deviceUnlockError(err)) {
            'RECOVERY_REQUIRED' => _text('Go back and verify this phone first.', 'Revenez en arrière pour vérifier ce téléphone.'),
            'Code 2FA incorrect.' => _text('Check the code for the new QR.', 'Vérifiez le code correspondant au nouveau QR.'),
            'Mot de passe incorrect.' => _text('Incorrect password.', 'Mot de passe incorrect.'),
            final message => message,
          };
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final setup = _setup;
    final accountContext = _context;
    final mustFetchFirst = _mustFetchFirst;
    final offerSetup = !_synced && accountContext?.canCreate == true;
    final legacyLink = !_synced && !offerSetup && accountContext?.otherDevices == 0;
    final waiting = _busy || (_searching && !_synced && !legacyLink);
    final accountName = accountContext?.accountName ?? '';
    final accountEmail = accountContext?.accountEmail ?? '';
    return PopScope(
      canPop: !widget.mandatory,
      child: Scaffold(
        appBar: AppBar(
          automaticallyImplyLeading: !widget.mandatory,
          title: Text(widget.replacing
              ? _text('Change authenticator app', 'Changer d’application 2FA')
              : _text('Two-factor authentication', 'Double authentification')),
        ),
        body: ListView(
          padding: const EdgeInsets.fromLTRB(20, 12, 20, 32),
          children: [
            if (accountName.isNotEmpty || accountEmail.isNotEmpty) ...[
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
                decoration: BoxDecoration(
                  color: scheme.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Row(
                  children: [
                    Icon(Icons.account_circle_outlined, color: scheme.onSurfaceVariant),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            accountName.isNotEmpty ? accountName : accountEmail,
                            style: TextStyle(color: scheme.onSurface, fontWeight: FontWeight.w600),
                            overflow: TextOverflow.ellipsis,
                          ),
                          if (accountName.isNotEmpty && accountEmail.isNotEmpty)
                            Text(
                              accountEmail,
                              style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13),
                              overflow: TextOverflow.ellipsis,
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 16),
            ],
            if (widget.mandatory && !mustFetchFirst) ...[
              Text(
                _text(
                  'LocalVault uses the 6-digit code from your authenticator app to protect your account and shared vaults.',
                  'LocalVault utilise le code à 6 chiffres de votre application d’authentification pour protéger votre compte et vos coffres partagés.',
                ),
                style: TextStyle(color: scheme.onSurface),
              ),
              const SizedBox(height: 16),
            ],
            if (_contextError.isNotEmpty) ...[
              Text(_contextError, style: TextStyle(color: scheme.error)),
              const SizedBox(height: 12),
              FilledButton(onPressed: _loadContext, child: Text(_text('Try again', 'Réessayer'))),
            ] else if (accountContext == null)
              const Center(child: CircularProgressIndicator())
            else if (mustFetchFirst) ...[
              if (offerSetup)
                Text(_text(
                  'No active code was found on this phone. If you already have one, check the account shown above before creating a new code.',
                  'Aucun code actif trouvé sur ce téléphone. Si vous avez déjà un code, vérifiez le compte affiché avant d’en créer un autre.',
                ))
              else if (legacyLink)
                Text(_text(
                  'This phone still needs to verify your existing two-factor settings with a linked device. Then enter your 6-digit code.',
                  'Ce téléphone doit encore vérifier vos réglages de double authentification auprès d’un appareil déjà lié. Saisissez ensuite votre code à 6 chiffres.',
                ))
              else
                Text(
                  _synced
                      ? _text('Enter the current 6-digit code from your authenticator app.',
                          'Saisissez le code à 6 chiffres affiché dans votre application d’authentification.')
                      : _text('Unlock LocalVault on your other device and leave it open. This phone will connect automatically.',
                          'Déverrouillez LocalVault sur votre autre appareil et laissez-le ouvert. Ce téléphone se connectera automatiquement.'),
                  style: TextStyle(color: scheme.onSurface),
                ),
              const SizedBox(height: 16),
              if (offerSetup)
                FilledButton(
                  onPressed: _busy ? null : _confirmOtherDevicesGone,
                  child: Text(_text('Set up a new code', 'Configurer un nouveau code')),
                )
              else
                FilledButton.icon(
                  onPressed: waiting
                      ? null
                      : legacyLink || _synced
                          ? () => _verifyExisting(linked: legacyLink)
                          : _syncFirst,
                  icon: waiting && ModalRoute.of(context)?.isCurrent == true
                      ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
                      : Icon(_synced ? Icons.verified_user_outlined : Icons.sync_rounded, size: 18),
                  label: Text(_busy
                      ? _text('Verifying…', 'Vérification en cours…')
                      : _synced
                          ? _text('Verify my code', 'Vérifier mon code')
                          : waiting
                              ? _text('Connecting…', 'Connexion en cours…')
                              : _text('Try again', 'Réessayer')),
                ),
              if (legacyLink && _error.isNotEmpty) ...[
                const SizedBox(height: 12),
                Text(_error, style: TextStyle(color: scheme.error)),
              ],
              if (legacyLink && !_busy) ...[
                const SizedBox(height: 16),
                Text(_text(
                  'Optional: on your Mac, click your account in LocalVault and choose “Set up another device…” to display a QR code.',
                  'Facultatif : dans LocalVault sur le Mac, cliquez sur votre compte puis sur « Configurer un autre appareil… » pour afficher un QR code.',
                )),
                OutlinedButton.icon(
                  onPressed: () => _verifyExisting(scan: true),
                  icon: const Icon(Icons.qr_code_scanner, size: 18),
                  label: Text(_text('Scan the QR code on my Mac', 'Scanner le QR code du Mac')),
                ),
              ],
            ] else ...[
              if (!widget.replacing && !widget.freshAccount)
                TextButton(
                  onPressed: _busy ? null : () {
                    _password.clear();
                    _code.clear();
                    setState(() {
                      _requestedSetup = false;
                      _setup = null;
                      _setupError = '';
                      _error = '';
                    });
                    unawaited(_syncFirst());
                  },
                  child: Text(_text('Back to recovery', 'Retour à la récupération')),
                ),
              if (widget.mandatory) ...[
                Text(
                  _text('Set up a new authenticator code', 'Configurer un nouveau code d’authentification'),
                  style: TextStyle(color: scheme.onSurface, fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 8),
              ],
              Text(
                widget.replacing
                    ? _text('Scan this QR with your new authenticator app. This changes the setup on all devices.',
                        'Scannez ce QR avec votre nouvelle application d’authentification. Le changement vaut pour tous vos appareils.')
                    : _text('On this phone, copy the setup key into your authenticator app. On another device, scan the QR code. Then enter the generated code.',
                        'Sur ce téléphone, copiez la clé dans votre application d’authentification. Sur un autre appareil, scannez le QR code. Saisissez ensuite le code généré.'),
                style: TextStyle(color: scheme.onSurfaceVariant),
              ),
              const SizedBox(height: 20),
              if (_setupError.isNotEmpty) ...[
                Text(_setupError, style: TextStyle(color: scheme.error)),
                const SizedBox(height: 12),
                FilledButton(onPressed: _begin, child: Text(_text('Try again', 'Réessayer'))),
              ] else if (setup == null)
                const Center(child: CircularProgressIndicator())
              else ...[
                Center(
                  child: Container(
                    padding: const EdgeInsets.all(12),
                    decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(14)),
                    child: QrImageView(data: setup.otpauthUri, version: QrVersions.auto, size: 190),
                  ),
                ),
                const SizedBox(height: 8),
                Center(
                  child: TextButton.icon(
                    onPressed: () async {
                      await BiometricStore.copySecretWithAutoClear(setup.otpauthUri);
                      if (!context.mounted) return;
                      ScaffoldMessenger.of(context).showSnackBar(
                        SnackBar(content: Text(_text('Link copied. Paste it in your authenticator app.', 'Lien copié. Collez-le dans votre application d’authentification.'))),
                      );
                    },
                    icon: const Icon(Icons.copy_rounded, size: 16),
                    label: Text(_text('Copy link', 'Copier le lien')),
                  ),
                ),
                Center(
                  child: TextButton.icon(
                    onPressed: () async {
                      await BiometricStore.copySecretWithAutoClear(setup.secret);
                      if (!context.mounted) return;
                      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(
                        _text('Key copied. Paste it in your authenticator app.',
                            'Clé copiée. Collez-la dans votre application d’authentification.'),
                      )));
                    },
                    icon: const Icon(Icons.key, size: 16),
                    label: Text(_text('Copy setup key', 'Copier la clé')),
                  ),
                ),
                const SizedBox(height: 12),
                TextField(
                  controller: _password,
                  obscureText: true,
                  autofillHints: const [AutofillHints.password],
                  decoration: InputDecoration(
                    labelText: _text('Password', 'Mot de passe'),
                    helperText: _text('To confirm your identity.', 'Pour confirmer que c’est bien vous.'),
                  ),
                ),
                if (widget.replacing) ...[
                  const SizedBox(height: 12),
                  TextField(
                    controller: _currentCode,
                    keyboardType: TextInputType.number,
                    autofillHints: const [AutofillHints.oneTimeCode],
                    maxLength: 6,
                    decoration: InputDecoration(labelText: _text('Code from previous app', 'Code de l’ancienne application'), counterText: ''),
                  ),
                ],
                const SizedBox(height: 12),
                TextField(
                  controller: _code,
                  keyboardType: TextInputType.number,
                  autofillHints: const [AutofillHints.oneTimeCode],
                  maxLength: 6,
                  decoration: InputDecoration(
                    labelText: widget.replacing ? _text('Code from new app', 'Code de la nouvelle application') : _text('6-digit code', 'Code à 6 chiffres'),
                    counterText: '',
                  ),
                  onSubmitted: (_) => _confirm(),
                ),
                const SizedBox(height: 16),
                FilledButton(
                  onPressed: _busy ? null : _confirm,
                  child: Text(
                    _busy
                        ? _text('Please wait…', 'Patientez…')
                        : widget.replacing
                            ? _text('Change app', 'Changer d’application')
                            : _text('Enable', 'Activer'),
                  ),
                ),
              ],
            ],
            if (_error.isNotEmpty && !(mustFetchFirst && legacyLink)) ...[
              const SizedBox(height: 12),
              Text(_error, style: TextStyle(color: scheme.error)),
            ],
          ],
        ),
      ),
    );
  }
}

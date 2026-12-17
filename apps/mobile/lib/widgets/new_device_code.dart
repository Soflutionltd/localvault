import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';

/// Refusal sent when a vault opens on a phone that has never been shown the account's 2FA code.
const newDeviceNeedsTotp = 'NEW_DEVICE_NEEDS_TOTP';

bool get _french =>
    WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';

String deviceUnlockError(Object error) {
  final raw = error is StateError ? error.message : error.toString().trim();
  final message = raw.startsWith('AnyhowException(') && raw.endsWith(')')
      ? raw.substring('AnyhowException('.length, raw.length - 1).trim()
      : raw;
  return switch (message) {
    'DEVICE_ID_UNAVAILABLE' =>
      _french
          ? 'Impossible de reconnaître cet appareil. Déverrouillez le téléphone et réessayez.'
          : 'Cannot recognize this device. Unlock your phone and try again.',
    'BACKUP_WRITE_FAILED' || 'INVALID_BACKUP_PATH' =>
      _french
          ? 'Sauvegarde impossible. Vérifiez le dossier et l’espace disponible.'
          : 'Backup failed. Check the folder and available space.',
    'SESSION_CHANGED' =>
      _french
          ? 'Le compte ouvert a changé. Vérifiez le compte et réessayez.'
          : 'The active account changed. Check the account and try again.',
    'DEVICE_PROOF_REQUIRED' =>
      _french
          ? 'Vérifiez votre identité sur ce téléphone avant d’associer un appareil.'
          : 'Verify your identity on this phone before linking another device.',
    'INVALID_PAIRING_QR' =>
      _french
          ? 'QR code invalide ou expiré. Scannez un nouveau code.'
          : 'Invalid or expired QR code. Scan a new code.',
    'OTP_RATE_LIMIT' =>
      _french
          ? 'Trop de codes incorrects. Attendez 90 secondes avant de réessayer.'
          : 'Too many incorrect codes. Wait 90 seconds before trying again.',
    'mot de passe incorrect' || 'mot de passe trop court' =>
      _french ? 'Mot de passe incorrect.' : 'Incorrect password.',
    'Trop d\'essais. Réessayez dans 15 minutes.' =>
      _french ? message : 'Too many attempts. Try again in 15 minutes.',
    'Code 2FA incorrect ou déjà utilisé.' =>
      _french
          ? 'Code incorrect, expiré ou déjà utilisé. Essayez le prochain code.'
          : 'Invalid, expired or already used code. Try the next code.',
    _ => message,
  };
}

/// Hands this phone's identifier to the vault engine. Done at launch; done again before opening a
/// vault, since the keychain cannot be read while the phone is locked (a launch in the background).
Future<void> identifyThisDevice() async {
  await setDeviceId(deviceId: await BiometricStore.deviceIdentifier());
}

/// Runs [attempt] without a code and, when this phone has never been shown the account's 2FA
/// code, asks for it and runs [attempt] again with it, until it matches or the person cancels.
Future<T> withNewDeviceCode<T>(
  BuildContext context,
  Future<T> Function(String? totpCode) attempt,
) async {
  await identifyThisDevice();
  try {
    return await attempt(null);
  } catch (err) {
    if (!err.toString().contains(newDeviceNeedsTotp)) rethrow;
  }
  if (!context.mounted) {
    throw StateError(_french ? 'Ouverture annulée.' : 'Unlock canceled.');
  }
  late T unlocked;
  final confirmed = await verifyDeviceCode(context, (code) async {
    unlocked = await attempt(code);
  });
  if (!confirmed) {
    throw StateError(_french ? 'Ouverture annulée.' : 'Unlock canceled.');
  }
  return unlocked;
}

/// Keep the same route during retries. Only the vault can confirm this device.
Future<bool> verifyDeviceCode(
  BuildContext context,
  Future<void> Function(String code) verify,
) async {
  if (!context.mounted) return false;
  Object? failure;
  StackTrace? trace;
  final confirmed = await Navigator.of(context, rootNavigator: true).push<bool>(
    MaterialPageRoute(
      builder: (_) => NewDeviceCodePage(
        verify: verify,
        onFailure: (error, stack) {
          failure = error;
          trace = stack;
        },
      ),
    ),
  );
  if (failure != null) Error.throwWithStackTrace(failure!, trace!);
  return confirmed == true;
}

class NewDeviceCodePage extends StatefulWidget {
  final Future<void> Function(String code) verify;
  final void Function(Object error, StackTrace stack) onFailure;

  const NewDeviceCodePage({
    super.key,
    required this.verify,
    required this.onFailure,
  });

  @override
  State<NewDeviceCodePage> createState() => _NewDeviceCodePageState();
}

class _NewDeviceCodePageState extends State<NewDeviceCodePage> {
  final _controller = TextEditingController();
  final _focus = FocusNode();
  bool _busy = false;
  String? _error;

  @override
  void dispose() {
    _controller.dispose();
    _focus.dispose();
    super.dispose();
  }

  Future<void> _changed(String value) async {
    if (_busy) return;
    if (_error != null) setState(() => _error = null);
    if (value.length != 6) return;
    setState(() => _busy = true);
    try {
      await widget.verify(value);
    } catch (error, stack) {
      if (!mounted) return;
      if (error.toString().contains('Code 2FA incorrect')) {
        _controller.clear();
        setState(() {
          _error = deviceUnlockError(error);
          _busy = false;
        });
        _focus.requestFocus();
        return;
      }
      widget.onFailure(error, stack);
      Navigator.of(context).pop(false);
      return;
    }
    if (mounted) Navigator.of(context).pop(true);
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final label = _french ? 'Code à 6 chiffres' : '6-digit code';
    return PopScope(
      canPop: !_busy,
      child: Scaffold(
        appBar: AppBar(
          automaticallyImplyLeading: false,
          leading: _busy ? null : const BackButton(),
          title: Text(
            _french ? 'Double authentification' : 'Two-factor authentication',
          ),
        ),
        body: SafeArea(
          child: ListView(
            padding: const EdgeInsets.fromLTRB(24, 28, 24, 20),
            children: [
              Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 420),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Align(
                        alignment: AlignmentDirectional.centerStart,
                        child: Icon(
                          Icons.phonelink_lock_rounded,
                          color: colors.primary,
                          size: 38,
                        ),
                      ),
                      const SizedBox(height: 20),
                      Text(
                        label,
                        style: theme.textTheme.headlineSmall?.copyWith(
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(height: 10),
                      Text(
                        _french
                            ? 'Saisissez le code LocalVault de votre application d’authentification.'
                            : 'Enter the LocalVault code from your authenticator app.',
                        style: theme.textTheme.bodyLarge?.copyWith(
                          color: colors.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(height: 24),
                      // One editable field keeps iOS AutoFill, paste and VoiceOver intact.
                      Stack(
                        alignment: Alignment.center,
                        children: [
                          ExcludeSemantics(
                            child: ListenableBuilder(
                              listenable: Listenable.merge([
                                _controller,
                                _focus,
                              ]),
                              builder: (context, _) => Row(
                                children: [
                                  for (var index = 0; index < 6; index++) ...[
                                    if (index > 0)
                                      SizedBox(width: index == 3 ? 14 : 6),
                                    Expanded(child: _digit(index, colors)),
                                  ],
                                ],
                              ),
                            ),
                          ),
                          Positioned.fill(
                            child: Semantics(
                              label: label,
                              child: TextField(
                                controller: _controller,
                                focusNode: _focus,
                                autofocus: true,
                                readOnly: _busy,
                                showCursor: false,
                                style: const TextStyle(
                                  color: Colors.transparent,
                                ),
                                keyboardType: TextInputType.number,
                                autofillHints: const [
                                  AutofillHints.oneTimeCode,
                                ],
                                autocorrect: false,
                                enableSuggestions: false,
                                inputFormatters: [
                                  FilteringTextInputFormatter.digitsOnly,
                                  LengthLimitingTextInputFormatter(6),
                                ],
                                decoration: null,
                                onChanged: _changed,
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 16),
                      if (_error != null)
                        Semantics(
                          liveRegion: true,
                          child: Text(
                            _error!,
                            style: TextStyle(color: colors.error),
                          ),
                        ),
                      if (_busy)
                        const Center(
                          child: CircularProgressIndicator.adaptive(),
                        )
                      else
                        TextButton(
                          onPressed: () => Navigator.pop(context),
                          child: Text(_french ? 'Annuler' : 'Cancel'),
                        ),
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _digit(int index, ColorScheme colors) {
    final digits = _controller.text;
    final selected = _controller.selection;
    final active =
        !_busy &&
        _focus.hasFocus &&
        index ==
            (selected.isValid ? selected.extentOffset : digits.length).clamp(
              0,
              5,
            );
    return Container(
      height: 58,
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: colors.surface,
        borderRadius: BorderRadius.circular(12),
        border: Border.all(
          color: _error != null
              ? colors.error
              : active
              ? colors.primary
              : colors.outlineVariant,
          width: active ? 2 : 1,
        ),
      ),
      child: FittedBox(
        fit: BoxFit.scaleDown,
        child: Text(
          index < digits.length ? digits[index] : '',
          style: const TextStyle(fontSize: 26, fontWeight: FontWeight.w600),
        ),
      ),
    );
  }
}

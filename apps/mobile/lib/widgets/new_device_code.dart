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
    'BACKUP_WRITE_FAILED' || 'INVALID_BACKUP_PATH' => _french
        ? 'Sauvegarde impossible. Vérifiez le dossier et l’espace disponible.'
        : 'Backup failed. Check the folder and available space.',
    'SESSION_CHANGED' => _french
        ? 'Le compte ouvert a changé. Vérifiez le compte et réessayez.'
        : 'The active account changed. Check the account and try again.',
    'DEVICE_PROOF_REQUIRED' => _french
        ? 'Vérifiez votre identité sur ce téléphone avant d’associer un appareil.'
        : 'Verify your identity on this phone before linking another device.',
    'INVALID_PAIRING_QR' => _french
        ? 'QR code invalide ou expiré. Scannez un nouveau code.'
        : 'Invalid or expired QR code. Scan a new code.',
    'OTP_RATE_LIMIT' => _french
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
  String? problem;
  while (true) {
    if (!context.mounted) {
      throw StateError(_french ? 'Ouverture annulée.' : 'Unlock canceled.');
    }
    final code = await showDialog<String>(
      context: context,
      barrierDismissible: false,
      builder: (_) => NewDeviceCodeDialog(problem: problem),
    );
    if (code == null) {
      throw StateError(_french ? 'Ouverture annulée.' : 'Unlock canceled.');
    }
    try {
      return await attempt(code);
    } catch (err) {
      final message = err.toString();
      if (!message.contains('Code 2FA incorrect')) rethrow;
      problem = deviceUnlockError(err);
    }
  }
}

class NewDeviceCodeDialog extends StatefulWidget {
  final String? problem;

  final bool recovering;

  const NewDeviceCodeDialog({super.key, this.problem, this.recovering = false});

  @override
  State<NewDeviceCodeDialog> createState() => _NewDeviceCodeDialogState();
}

class _NewDeviceCodeDialogState extends State<NewDeviceCodeDialog> {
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
    final problem = widget.problem;
    return AlertDialog(
      scrollable: true,
      title: Text(widget.recovering
          ? (_french ? 'Vérifier mon code' : 'Verify my code')
          : (_french ? 'Nouvel appareil' : 'New device')),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            _french
                ? 'Pour ouvrir ce compte sur ce téléphone, saisissez le code à 6 chiffres de votre application d’authentification.'
                : 'To open this account on this phone, enter the 6-digit code from your authenticator app.',
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _controller,
            autofocus: true,
            keyboardType: TextInputType.number,
            autofillHints: const [AutofillHints.oneTimeCode],
            inputFormatters: [FilteringTextInputFormatter.digitsOnly],
            maxLength: 6,
            decoration: InputDecoration(
              hintText: _french ? 'Code à 6 chiffres' : '6-digit code',
              errorMaxLines: 4,
              counterText: '',
              errorText: _incomplete
                  ? (_french
                        ? 'Saisissez le code à 6 chiffres.'
                        : 'Enter the 6-digit code.')
                  : problem,
            ),
            onSubmitted: (_) => _submit(),
          ),
        ],
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(context),
          child: Text(_french ? 'Annuler' : 'Cancel'),
        ),
        FilledButton(
          onPressed: _submit,
          child: Text(_french ? 'Ouvrir' : 'Open'),
        ),
      ],
    );
  }
}

import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';

/// Refusal sent when a vault opens on a phone that has never been shown the account's 2FA code.
const newDeviceNeedsTotp = 'NEW_DEVICE_NEEDS_TOTP';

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
      throw StateError('Ouverture annulée.');
    }
    final code = await showDialog<String>(
      context: context,
      barrierDismissible: false,
      builder: (_) => _NewDeviceCodeDialog(problem: problem),
    );
    if (code == null) {
      throw StateError('Ouverture annulée : le code 2FA est demandé une fois sur chaque nouvel appareil.');
    }
    try {
      return await attempt(code);
    } catch (err) {
      final message = err.toString();
      if (!message.contains('Code 2FA incorrect')) rethrow;
      problem = 'Code 2FA incorrect ou déjà utilisé.';
    }
  }
}

class _NewDeviceCodeDialog extends StatefulWidget {
  final String? problem;

  const _NewDeviceCodeDialog({this.problem});

  @override
  State<_NewDeviceCodeDialog> createState() => _NewDeviceCodeDialogState();
}

class _NewDeviceCodeDialogState extends State<_NewDeviceCodeDialog> {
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
      title: const Text('Nouvel appareil'),
      content: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Text(
            'C\'est la première fois que ce compte s\'ouvre sur ce téléphone. Saisissez le code à 6 chiffres de votre application d\'authentification (Google Authenticator ou autre). Il ne sera plus demandé ici ensuite.',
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
              errorText: _incomplete ? 'Saisissez le code 2FA à 6 chiffres.' : problem,
            ),
            onSubmitted: (_) => _submit(),
          ),
        ],
      ),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context), child: const Text('Annuler')),
        FilledButton(onPressed: _submit, child: const Text('Ouvrir')),
      ],
    );
  }
}

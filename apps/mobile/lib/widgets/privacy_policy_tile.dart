import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:url_launcher/url_launcher.dart';

class PrivacyPolicyTile extends StatelessWidget {
  const PrivacyPolicyTile({super.key, this.open});

  final Future<bool> Function(Uri)? open;
  static final _policy = Uri.https(
    'github.com',
    '/Soflutionltd/localvault/blob/main/PRIVACY.md',
  );

  Future<void> _openPolicy(BuildContext context, bool french) async {
    bool opened;
    try {
      opened =
          await (open?.call(_policy) ??
              launchUrl(_policy, mode: LaunchMode.externalApplication));
    } on PlatformException {
      opened = false;
    }
    if (!opened && context.mounted) {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text(
            french
                ? 'Impossible d’ouvrir la politique de confidentialité.'
                : 'Could not open the privacy policy.',
          ),
        ),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final french =
        WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
    return ListTile(
      title: Text(french ? 'Politique de confidentialité' : 'Privacy policy'),
      trailing: const Icon(Icons.open_in_new_rounded, size: 18),
      onTap: () => _openPolicy(context, french),
    );
  }
}

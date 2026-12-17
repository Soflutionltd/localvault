import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/transfer_key.dart';
import 'package:mobile/src/rust/api/vault.dart';

typedef TransferSelection = ({TransferKey? key, String? target});
Future<TransferSelection?> chooseTransfer(
  BuildContext context,
  List<TransferKey> keys,
  String accountName,
  List<MobileVault> vaults, {
  String? source,
}) async {
  final french =
      WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
  final selection = await showDialog<int>(
    context: context,
    barrierDismissible: false,
    builder: (ctx) => AlertDialog(
      title: Text(
        french ? 'Transfert vers $accountName' : 'Transfer to $accountName',
      ),
      content: SizedBox(
        width: double.maxFinite,
        child: ListView(
          shrinkWrap: true,
          children: [
            if (source != null) Text(french ? 'Depuis $source' : 'From $source'),
            Text(
              keys.isEmpty
                  ? (french
                        ? 'Ce transfert ne contient aucune clé d’accès.'
                        : 'This transfer contains no passkeys.')
                  : (french
                        ? 'Choisissez une seule clé. Les autres données resteront hors du coffre.'
                        : 'Choose one passkey. Other data will stay out of the vault.'),
            ),
            for (final (index, key) in keys.indexed)
              ListTile(
                title: Text(key.site),
                subtitle: Text(
                  keys
                              .where(
                                (other) =>
                                    other.site == key.site &&
                                    other.username == key.username,
                              )
                              .length >
                          1
                      ? '${key.username} · ${french ? "Clé" : "Key"} ${index + 1}'
                      : key.username,
                ),
                onTap: () => Navigator.pop(ctx, index),
              ),
          ],
        ),
      ),
      actions: [
        TextButton(
          onPressed: () => Navigator.pop(ctx),
          child: Text(french ? 'Annuler' : 'Cancel'),
        ),
        TextButton(
          onPressed: () => Navigator.pop(ctx, -1),
          child: Text(
            french ? 'Importer toutes les fiches' : 'Import all entries',
          ),
        ),
      ],
    ),
  );
  if (!context.mounted) return null;
  if (selection == null) return null;
  final key = selection < 0 ? null : keys[selection];
  if (key == null) {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(
          french ? 'Importer toutes les fiches ?' : 'Import all entries?',
        ),
        content: Text(
          french
              ? 'Les identifiants, mots de passe et clés seront importés dans les coffres correspondants. Vérifiez les noms des coffres partagés avant de continuer.'
              : 'Logins, passwords and passkeys will be imported into matching vaults. Check shared vault names before continuing.',
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx, false),
            child: Text(french ? 'Annuler' : 'Cancel'),
          ),
          FilledButton(
            onPressed: () => Navigator.pop(ctx, true),
            child: Text(french ? 'Tout importer' : 'Import all'),
          ),
        ],
      ),
    );
    if (confirmed != true) return null;
  }
  String? target;
  if (!context.mounted) return null;
  if (key != null) {
    target = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: Text(
          french
              ? 'Enregistrer la clé de ${key.site}'
              : 'Save the passkey for ${key.site}',
        ),
        content: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              Text(key.username),
              Text(
                french
                    ? 'Choisissez le coffre de la fiche existante. Les membres d’un coffre partagé pourront utiliser cette clé.'
                    : 'Choose the vault with the existing login. Members of a shared vault can use this passkey.',
              ),
              for (final vault in vaults)
                ListTile(
                  title: Text(vault.name),
                  subtitle: Text(
                    vault.kind == 'personal'
                        ? (french ? 'Personnel' : 'Personal')
                        : (french ? 'Partagé' : 'Shared'),
                  ),
                  onTap: () => Navigator.pop(ctx, vault.id),
                ),
            ],
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(french ? 'Annuler' : 'Cancel'),
          ),
        ],
      ),
    );
    if (!context.mounted) return null;
    if (target == null) return null;
  }

  return (key: key, target: target);
}

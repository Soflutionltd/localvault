import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/backup_setup_page.dart';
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
  String text(String english, String frenchText) =>
      french ? frenchText : english;
  final title = text('Import', 'Importer');
  final destination = text(
    'Transfer to $accountName',
    'Transfert vers $accountName',
  );
  final origin = source == null ? null : text('From $source', 'Depuis $source');

  Future<T?> step<T>({
    required String heading,
    required String description,
    required List<Widget> Function(BuildContext) options,
  }) => Navigator.of(context).push<T>(
    MaterialPageRoute(
      builder: (ctx) => ProtectionPage(
        title: title,
        icon: Icons.move_to_inbox_outlined,
        heading: heading,
        description: description,
        children: [
          ...options(ctx),
          const SizedBox(height: 12),
          TextButton(
            onPressed: () => Navigator.pop(ctx),
            child: Text(text('Cancel', 'Annuler')),
          ),
        ],
      ),
    ),
  );

  final duplicates = <(String, String), int>{};
  for (final key in keys) {
    duplicates.update(
      (key.site, key.username),
      (count) => count + 1,
      ifAbsent: () => 1,
    );
  }
  final selection = await step<int>(
    heading: destination,
    description: [
      ?origin,
      if (keys.isNotEmpty)
        text(
          'Choose one passkey or import all entries.',
          'Choisissez une clé d’accès ou importez toutes les fiches.',
        )
      else
        text(
          'Review the destination before importing.',
          'Vérifiez la destination avant d’importer.',
        ),
    ].join('\n'),
    options: (ctx) => [
      OutlinedButton(
        onPressed: () => Navigator.pop(ctx, -1),
        child: Text(
          text('Import all entries', 'Importer toutes les fiches'),
          textAlign: TextAlign.center,
        ),
      ),
      if (keys.isNotEmpty) ...[
        const SizedBox(height: 16),
        Text(
          text(
            'Selecting one passkey leaves all other data out of the vault.',
            'Si vous choisissez une clé, les autres données resteront hors du coffre.',
          ),
        ),
      ],
      for (final (index, key) in keys.indexed)
        ListTile(
          title: Text(key.site),
          subtitle: Text(
            duplicates[(key.site, key.username)]! > 1
                ? '${key.username} · ${text("Key", "Clé")} ${index + 1}'
                : key.username,
          ),
          onTap: () => Navigator.pop(ctx, index),
        ),
    ],
  );
  if (!context.mounted || selection == null) return null;
  if (selection < 0) {
    final confirmed = await step<bool>(
      heading: text('Import all entries?', 'Importer toutes les fiches ?'),
      description: [
        ?origin,
        destination,
        text(
          'Logins, passwords and passkeys will be imported into matching vaults. Members of shared vaults may be able to access imported entries.',
          'Les identifiants, mots de passe et clés seront importés dans les coffres correspondants. Les membres des coffres partagés pourront avoir accès aux fiches importées.',
        ),
      ].join('\n'),
      options: (ctx) => [
        FilledButton(
          onPressed: () => Navigator.pop(ctx, true),
          child: Text(text('Import all', 'Tout importer')),
        ),
      ],
    );
    if (!context.mounted || confirmed != true) return null;
    return (key: null, target: null);
  }

  final key = keys[selection];
  final target = await step<String>(
    heading: text(
      'Save the passkey for ${key.site}',
      'Enregistrer la clé de ${key.site}',
    ),
    description: [
      key.username,
      destination,
      text(
        'Choose the vault with the existing login. Members of a shared vault can use this passkey.',
        'Choisissez le coffre de la fiche existante. Les membres d’un coffre partagé pourront utiliser cette clé.',
      ),
    ].join('\n'),
    options: (ctx) => [
      for (final vault in vaults)
        ListTile(
          title: Text(vault.name),
          subtitle: Text(
            vault.kind == 'personal'
                ? text('Personal', 'Personnel')
                : text('Shared', 'Partagé'),
          ),
          onTap: () => Navigator.pop(ctx, vault.id),
        ),
    ],
  );
  if (!context.mounted || target == null) return null;
  return (key: key, target: target);
}

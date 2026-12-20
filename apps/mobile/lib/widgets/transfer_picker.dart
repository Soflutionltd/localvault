import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/transfer_key.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/transfer_page.dart';

typedef TransferSelection = ({TransferKey? key, String? target});

Future<TransferSelection?> chooseTransfer(
  BuildContext context,
  List<TransferKey> keys,
  String accountName,
  List<MobileVault> vaults, {
  required MobileTransferPreview preview,
  String? source,
}) {
  const text = transferText;
  final destination = text(
    'Transfer to $accountName',
    'Transfert vers $accountName',
  );
  final origin = source?.split(' · ').first;
  final names = preview.collections;
  final routes = preview.routes;
  final review = routes.any(
    (route) =>
        route.action != MobileTransferAction.personal || route.source != null,
  );
  final privateFallback = routes.any(
    (route) =>
        route.action == MobileTransferAction.personal &&
        route.source != null &&
        !const {
          'personal',
          'personnel',
          'private',
          'privé',
        }.contains(route.source!.trim().toLowerCase()),
  );
  final excluded = routes.any(
    (route) =>
        route.action == MobileTransferAction.ambiguous ||
        route.action == MobileTransferAction.restricted,
  );
  final existing = routes.any(
    (route) => route.action == MobileTransferAction.existing,
  );
  final personal = text('Personal', 'Personnel');
  final unassigned = text('No source vault', 'Sans coffre source');

  Widget destinationRow(MobileTransferRoute route) {
    final sourceName = route.source;
    final label = sourceName == null
        ? unassigned
        : sourceName.isEmpty
        ? text('Multiple vaults', 'Plusieurs coffres')
        : sourceName;
    final (icon, target) = switch (route.action) {
      MobileTransferAction.personal => (Icons.shield_outlined, personal),
      MobileTransferAction.existing => (
        Icons.folder_outlined,
        text('Existing vault', 'Coffre existant'),
      ),
      MobileTransferAction.create => (
        Icons.create_new_folder_outlined,
        text('Create without invitations', 'Créer sans invitation'),
      ),
      MobileTransferAction.ambiguous => (
        Icons.info_outline,
        text(
          'Cannot import, ambiguous destination',
          'Import impossible, destination ambiguë',
        ),
      ),
      MobileTransferAction.restricted => (
        Icons.lock_outline,
        text(
          'Cannot import, restricted access',
          'Import impossible, accès restreint',
        ),
      ),
    };
    return TransferRow(icon, '$label (${route.entries})', value: target);
  }

  final passwords = preview.passwordsCount;
  final count = passwords > BigInt.zero ? passwords : preview.totalItems;
  final duplicates = <(String, String), int>{};
  for (final key in keys) {
    duplicates.update(
      (key.site, key.username),
      (value) => value + 1,
      ifAbsent: () => 1,
    );
  }
  var finished = false;
  void finish(BuildContext context, TransferSelection? selection) {
    if (finished || ModalRoute.of(context)?.isCurrent != true) return;
    finished = true;
    Navigator.pop<TransferSelection>(context, selection);
  }

  var confirming = false;
  var expanded = false;
  var picking = false;
  TransferKey? selected;
  return Navigator.of(context).push<TransferSelection>(
    MaterialPageRoute(
      builder: (ctx) => StatefulBuilder(
        builder: (context, update) {
          void cancel() => finish(ctx, null);
          final key = selected;
          if (picking) {
            void previous() => update(() {
              if (selected == null) {
                picking = false;
              } else {
                selected = null;
              }
            });

            final picker = Scaffold(
              appBar: AppBar(
                leading: TransferBackButton(onPressed: previous),
                title: Text(text('Passkeys', 'Clés d’accès')),
                actions: [
                  TextButton(
                    onPressed: cancel,
                    child: Text(text('Cancel', 'Annuler')),
                  ),
                ],
              ),
              body: SafeArea(
                child: ListView.builder(
                  padding: const EdgeInsets.all(16),
                  itemCount: 1 + (key == null ? keys.length : vaults.length),
                  itemBuilder: (_, index) {
                    if (index == 0) {
                      return TransferNote(
                        key == null
                            ? text(
                                'Only this passkey will be imported.',
                                'Seule cette clé sera importée.',
                              )
                            : text(
                                'Choose the vault for ${key.username} on ${key.site}. Members of a shared vault can use this passkey.',
                                'Choisissez le coffre de ${key.username} sur ${key.site}. Les membres d’un coffre partagé pourront utiliser cette clé.',
                              ),
                      );
                    }
                    if (key != null) {
                      final vault = vaults[index - 1];
                      return ListTile(
                        title: Text(vault.name),
                        subtitle: Text(
                          vault.kind == 'personal'
                              ? text('Personal', 'Personnel')
                              : text('Shared', 'Partagé'),
                        ),
                        onTap: () => finish(ctx, (key: key, target: vault.id)),
                      );
                    }
                    final entry = keys[index - 1];
                    return ListTile(
                      title: Text(entry.site),
                      subtitle: Text(
                        duplicates[(entry.site, entry.username)]! > 1
                            ? '${entry.username} · ${text("Key", "Clé")} $index'
                            : entry.username,
                      ),
                      onTap: () => update(() => selected = entry),
                    );
                  },
                ),
              ),
            );
            return PopScope(
              canPop: false,
              onPopInvokedWithResult: (didPop, _) {
                if (!didPop) previous();
              },
              child: picker,
            );
          }
          void importAll() => finish(ctx, (key: null, target: null));
          if (confirming) {
            return TransferPage(
              key: const ValueKey('destinations'),
              title: text('Vaults', 'Coffres'),
              icon: Icons.folder_outlined,
              caption: destination,
              onCancel: cancel,
              onBack: () => update(() => confirming = false),
              action: excluded
                  ? text('Import', 'Importer')
                  : text('Import all', 'Tout importer'),
              onAction: importAll,
              children: [
                TransferGroup([
                  for (final route in routes) destinationRow(route),
                ]),
                if (privateFallback)
                  TransferNote(
                    text(
                      'Missing vaults could be shared automatically. Their entries go to Personal.',
                      'Les coffres manquants pourraient être partagés automatiquement. Leurs fiches vont dans Personnel.',
                    ),
                  ),
                if (existing)
                  TransferNote(
                    text(
                      'Members of existing shared vaults can access entries imported into them.',
                      'Les membres des coffres partagés existants auront accès aux fiches qui y seront importées.',
                    ),
                  ),
              ],
            );
          }
          return TransferPage(
            title: origin == null
                ? text('Import', 'Importer')
                : text('From $origin', 'Depuis $origin'),
            count: count,
            caption: passwords > BigInt.zero
                ? passwordCount(passwords, added: false)
                : transferEntries(count, added: false),
            onCancel: cancel,
            action: review
                ? text('Review vaults', 'Vérifier les coffres')
                : text('Import all', 'Tout importer'),
            onAction: review
                ? () => update(() => confirming = true)
                : importAll,
            secondary: keys.isEmpty || vaults.isEmpty
                ? null
                : TextButton(
                    onPressed: () => update(() => picking = true),
                    child: Text(
                      text('Choose one passkey', 'Choisir une clé d’accès'),
                    ),
                  ),
            children: [
              TransferGroup([
                TransferRow(Icons.person_outline_rounded, destination),
                TransferRow(
                  Icons.vpn_key_outlined,
                  text('Passkeys received', 'Clés d’accès reçues'),
                  value: '${preview.passkeysCount}',
                ),
                if (source != null && source != origin)
                  TransferRow(
                    Icons.outbox_outlined,
                    text('Source', 'Source'),
                    value: source.substring(origin!.length + 3),
                  ),
                TransferRow(
                  Icons.folder_outlined,
                  text('Source vaults', 'Coffres source'),
                  value: names.isEmpty
                      ? text('Unspecified', 'Non précisés')
                      : expanded || names.length <= 2
                      ? names.join(', ')
                      : '${names.length}',
                  open: names.length <= 2
                      ? null
                      : () => update(() => expanded = !expanded),
                ),
              ]),
              if (preview.passkeysCount == BigInt.zero)
                TransferNote(
                  text(
                    'This transfer contains no passkeys. Check the selection in the source app if you expected some.',
                    'Ce transfert ne contient aucune clé d’accès. Si vous en attendiez, vérifiez la sélection dans l’application source.',
                  ),
                ),
              if (!review && routes.isNotEmpty)
                TransferNote(
                  text(
                    'Entries without a source vault go to Personal.',
                    'Les fiches sans coffre source vont dans Personnel.',
                  ),
                ),
            ],
          );
        },
      ),
    ),
  );
}

List<TransferRow> passkeyReportRows(
  MobileCxfReport report, {
  bool compact = false,
  VoidCallback? review,
}) {
  const text = transferText;
  final other =
      report.passkeysDeferred -
      report.passkeysUnmatched -
      report.passkeysVaultDeferred;
  TransferRow row(String en, String fr, BigInt count) =>
      TransferRow(Icons.vpn_key_outlined, text(en, fr), value: '$count');
  return [
    row('Passkeys received', 'Clés d’accès reçues', report.passkeysCount),
    row('Passkeys added', 'Clés d’accès ajoutées', report.passkeysImported),
    row(
      'Already saved',
      'Déjà enregistrées',
      report.passkeysSkipped - report.passkeysRepeated,
    ),
    if (report.passkeyDatesRepaired > BigInt.zero)
      row(
        'Creation dates corrected',
        'Dates de création corrigées',
        report.passkeyDatesRepaired,
      ),
    if (report.passkeysRepeated > BigInt.zero)
      row(
        'Repeated in the transfer',
        'Répétées dans le transfert',
        report.passkeysRepeated,
      ),
    TransferRow(
      Icons.vpn_key_outlined,
      text('Passkeys not imported', 'Clés d’accès non importées'),
      value: '${report.passkeysDeferred}',
      open: review,
    ),
    if (!compact && report.passkeysUnmatched > BigInt.zero)
      row(
        'No unique editable login for these passkeys',
        'Clés sans fiche unique modifiable',
        report.passkeysUnmatched,
      ),
    if (!compact && report.passkeysVaultDeferred > BigInt.zero)
      row(
        'Passkeys with no available destination',
        'Clés sans coffre de destination disponible',
        report.passkeysVaultDeferred,
      ),
    if (!compact && other > BigInt.zero)
      row(
        'Other passkey transfer issues',
        'Autres problèmes de transfert de clés',
        other,
      ),
  ];
}

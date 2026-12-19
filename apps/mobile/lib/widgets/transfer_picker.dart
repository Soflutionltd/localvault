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
  final shared = names.any(
    (name) => !const {
      'personal',
      'personnel',
      'private',
      'privé',
    }.contains(name.trim().toLowerCase()),
  );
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
  var confirming = false;
  var expanded = false;
  var picking = false;
  TransferKey? selected;
  return Navigator.of(context).push<TransferSelection>(
    MaterialPageRoute(
      builder: (ctx) => StatefulBuilder(
        builder: (context, update) {
          void cancel() => Navigator.pop(ctx);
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
                        onTap: () =>
                            Navigator.pop(ctx, (key: key, target: vault.id)),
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
          final review = shared && !confirming;
          return TransferPage(
            title: origin == null
                ? text('Import', 'Importer')
                : text('From $origin', 'Depuis $origin'),
            count: count,
            caption: passwords > BigInt.zero
                ? passwordCount(passwords, added: false)
                : transferEntries(count, added: false),
            onCancel: cancel,
            onBack: confirming ? () => update(() => confirming = false) : null,
            action: review
                ? text('Import all entries', 'Importer toutes les fiches')
                : text('Import all', 'Tout importer'),
            onAction: review
                ? () => update(() => confirming = true)
                : () => Navigator.pop<TransferSelection>(ctx, (
                    key: null,
                    target: null,
                  )),
            secondary: keys.isEmpty || vaults.isEmpty || confirming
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
                      : expanded || confirming || names.length <= 2
                      ? names.join(', ')
                      : '${names.length}',
                  open: names.length <= 2 || confirming
                      ? null
                      : () => update(() => expanded = !expanded),
                ),
              ]),
              if (shared)
                TransferNote(
                  text(
                    'Members can access entries imported into matching shared vaults.',
                    'Les membres des coffres partagés correspondants auront accès aux fiches importées.',
                  ),
                ),
              if (names.isEmpty)
                TransferNote(
                  text(
                    'Entries without a matching vault will be left out.',
                    'Les fiches sans coffre correspondant seront ignorées.',
                  ),
                ),
            ],
          );
        },
      ),
    ),
  );
}

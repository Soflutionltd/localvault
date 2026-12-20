import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/transfer_page.dart';
import 'package:mobile/widgets/transfer_picker.dart';

class ExportApprovalPage extends StatefulWidget {
  const ExportApprovalPage({
    super.key,
    required this.name,
    required this.vaults,
  });
  final String name;
  final int vaults;

  @override
  State<ExportApprovalPage> createState() => _ExportApprovalPageState();
}

class _ExportApprovalPageState extends State<ExportApprovalPage> {
  bool matches = false;
  @override
  Widget build(BuildContext context) {
    const text = transferText;
    void cancel() => Navigator.of(context).pop(false);
    return TransferPage(
      title: text('Export', 'Exporter'),
      icon: Icons.ios_share_rounded,
      caption: text('Export my data', 'Exporter mes données'),
      onBack: cancel,
      action: text('Start export', 'Démarrer l’exportation'),
      onAction: matches && widget.name.isNotEmpty
          ? () => Navigator.pop(context, true)
          : null,
      children: [
        TransferNote(
          text(
            'Choose a destination app in iOS in the next step.',
            'À l’étape suivante, choisissez l’application de destination dans iOS.',
          ),
        ),
        TransferGroup([
          TransferRow(
            Icons.account_circle_outlined,
            text('Account', 'Compte'),
            value: widget.name,
          ),
          TransferRow(
            Icons.folder_outlined,
            text('Vaults', 'Coffres'),
            value: '${widget.vaults}',
          ),
        ]),
        TransferNote(
          text(
            'The app will receive passwords, passkeys, 2FA secrets, notes and custom fields from all vaults in this account.',
            'L’application recevra les mots de passe, les clés d’accès, les secrets 2FA, les notes et les champs personnalisés de tous les coffres de ce compte.',
          ),
        ),
        Text(
          text(
            'Type the account name to confirm.',
            'Saisissez le nom du compte pour confirmer.',
          ),
        ),
        const SizedBox(height: 10),
        TextField(
          autocorrect: false,
          enableSuggestions: false,
          decoration: InputDecoration(
            labelText: text('Account name', 'Nom du compte'),
            border: const OutlineInputBorder(),
          ),
          onChanged: (value) =>
              setState(() => matches = value.trim() == widget.name),
        ),
        TextButton(onPressed: cancel, child: Text(text('Cancel', 'Annuler'))),
      ],
    );
  }
}

class ImportProgressPage extends StatelessWidget {
  const ImportProgressPage({
    super.key,
    required this.routes,
    required this.saved,
  });
  final int? routes;
  final ValueNotifier<bool> saved;
  @override
  Widget build(BuildContext context) {
    const text = transferText;
    return PopScope(
      canPop: false,
      child: Scaffold(
        backgroundColor: Theme.of(context).colorScheme.surfaceContainerLow,
        appBar: AppBar(
          automaticallyImplyLeading: false,
          title: Text(text('Import in progress', 'Import en cours')),
        ),
        body: SafeArea(
          child: Center(
            child: SingleChildScrollView(
              padding: const EdgeInsets.all(20),
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 440),
                child: Column(
                  children: [
                    const SizedBox.square(
                      dimension: 72,
                      child: Stack(
                        fit: StackFit.expand,
                        children: [
                          CircularProgressIndicator(),
                          Icon(Icons.lock_rounded),
                        ],
                      ),
                    ),
                    const SizedBox(height: 24),
                    Text(
                      text('Importing entries', 'Import des fiches'),
                      style: Theme.of(context).textTheme.titleLarge,
                    ),
                    const SizedBox(height: 12),
                    TransferNote(
                      text(
                        'Keep LocalVault open until the import finishes.',
                        'Gardez LocalVault ouvert jusqu’à la fin de l’import.',
                      ),
                    ),
                    ValueListenableBuilder<bool>(
                      valueListenable: saved,
                      builder: (_, done, _) => Semantics(
                        liveRegion: true,
                        child: TransferGroup([
                          if (routes != null)
                            TransferRow(
                              Icons.check_circle_outline,
                              text('Vaults reviewed', 'Coffres vérifiés'),
                              value: '$routes',
                            ),
                          TransferRow(
                            done ? Icons.check_circle_outline : Icons.sync,
                            done
                                ? text('Entries processed', 'Fiches traitées')
                                : text(
                                    'Saving entries',
                                    'Enregistrement en cours',
                                  ),
                          ),
                          TransferRow(
                            done ? Icons.sync : Icons.radio_button_unchecked,
                            text('Import summary', 'Bilan de l’import'),
                          ),
                        ]),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class TransferSummary extends StatelessWidget {
  const TransferSummary(this.report, {super.key});
  final MobileCxfReport report;

  String _reason(String reason) {
    const text = transferText;
    return switch (reason) {
      'incomplete_key' => text(
        'Incomplete passkey data',
        'Données de clé incomplètes',
      ),
      'unsupported' => text(
        'Unsupported entry type',
        'Type de fiche non pris en charge',
      ),
      'invalid_totp' => text('Invalid 2FA setup', 'Configuration 2FA invalide'),
      'unassigned' => text(
        'No destination selected',
        'Aucune destination choisie',
      ),
      'missing_vault' => text('Destination unavailable', 'Coffre indisponible'),
      'read_only' => text(
        'Read-only or restricted vault',
        'Coffre en lecture seule ou restreint',
      ),
      'ambiguous_vault' => text(
        'Multiple possible vaults',
        'Plusieurs coffres possibles',
      ),
      'other_vault' => text(
        'Match in another vault',
        'Correspondance dans un autre coffre',
      ),
      'protected' => text('Archived or linked entry', 'Fiche archivée ou liée'),
      'multiple' => text(
        'Multiple possible logins',
        'Plusieurs identifiants possibles',
      ),
      'no_login' => text(
        'No matching login',
        'Aucun identifiant correspondant',
      ),
      'related' => text(
        'Related site, identity uncertain',
        'Site apparenté, identité incertaine',
      ),
      'identity' => text(
        'Site or username not confirmed',
        'Site ou identifiant non confirmé',
      ),
      _ => text('No unique editable login', 'Aucune fiche unique modifiable'),
    };
  }

  void _review(
    BuildContext context,
    List<MobileTransferIssue> issues,
    String title,
  ) {
    Navigator.push(
      context,
      MaterialPageRoute<void>(
        builder: (ctx) => Scaffold(
          appBar: AppBar(
            title: Text(title),
            leading: TransferBackButton(onPressed: () => Navigator.pop(ctx)),
          ),
          body: SafeArea(
            child: ListView.builder(
              itemCount: issues.length,
              itemBuilder: (_, index) {
                final issue = issues[index];
                return ListTile(
                  title: Text(
                    issue.label.isEmpty
                        ? transferText('Untitled entry', 'Fiche sans titre')
                        : issue.label,
                  ),
                  subtitle: Text(
                    [
                      if (issue.source.isNotEmpty) issue.source,
                      _reason(issue.reason),
                    ].join(' · '),
                  ),
                  trailing: issue.passkeys > BigInt.zero
                      ? Text(
                          transferText(
                            'Passkeys · ${issue.passkeys}',
                            'Clés · ${issue.passkeys}',
                          ),
                        )
                      : null,
                );
              },
            ),
          ),
        ),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    const text = transferText;
    final unchanged =
        report.totalItems -
        report.itemsCreated -
        report.itemsUpdated -
        report.itemsDeferred;
    final entries = text('Entries to review', 'Fiches à vérifier');
    final keys = report.review
        .where((issue) => issue.passkeys > BigInt.zero)
        .toList();
    // CXF files can include a malformed key without a usable parent entry.
    final unlisted =
        report.passkeysDeferred -
        keys.fold<BigInt>(
          BigInt.zero,
          (count, issue) => count + issue.passkeys,
        );
    if (unlisted > BigInt.zero) {
      keys.add(
        MobileTransferIssue(
          label: text('Unidentified passkeys', 'Clés non identifiées'),
          source: '',
          passkeys: unlisted,
          reason: 'incomplete_key',
        ),
      );
    }
    return Column(
      children: [
        TransferGroup([
          TransferRow(
            Icons.add_circle_outline,
            text('Entries created', 'Fiches créées'),
            value: '${report.itemsCreated}',
          ),
          TransferRow(
            Icons.edit_outlined,
            text('Entries updated', 'Fiches mises à jour'),
            value: '${report.itemsUpdated}',
          ),
          TransferRow(
            Icons.check_circle_outline,
            text('Entries unchanged', 'Fiches inchangées'),
            value: '$unchanged',
          ),
          TransferRow(
            Icons.info_outline,
            entries,
            value: '${report.itemsDeferred}',
            open: report.review.isEmpty
                ? null
                : () => _review(context, report.review, entries),
          ),
        ]),
        if (report.passkeysCount > BigInt.zero)
          TransferGroup(
            passkeyReportRows(
              report,
              compact: true,
              review: keys.isEmpty
                  ? null
                  : () => _review(
                      context,
                      keys,
                      text('Passkeys to review', 'Clés à vérifier'),
                    ),
            ),
          ),
        if (report.passkeysUnmatched > BigInt.zero)
          TransferNote(
            text(
              'Some passkeys could not be linked to a single editable login.',
              'Certaines clés n’ont pas pu être rattachées à une seule fiche modifiable.',
            ),
          ),
      ],
    );
  }
}

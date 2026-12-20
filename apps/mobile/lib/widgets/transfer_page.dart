import 'package:material_ui/material_ui.dart';

String transferText(String en, String fr) =>
    WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr'
    ? fr
    : en;

String passwordCount(BigInt count, {required bool added}) {
  final singular = count == BigInt.one;
  return added
      ? transferText(
          singular ? 'Password imported' : 'Passwords imported',
          singular ? 'Mot de passe importé' : 'Mots de passe importés',
        )
      : transferText(
          singular ? 'Password detected' : 'Passwords detected',
          singular ? 'Mot de passe détecté' : 'Mots de passe détectés',
        );
}

String transferEntries(BigInt count, {required bool added}) {
  final singular = count == BigInt.one;
  return added
      ? transferText(
          singular ? 'Entry changed' : 'Entries changed',
          count <= BigInt.one ? 'Fiche modifiée' : 'Fiches modifiées',
        )
      : transferText(
          singular ? 'Entry detected' : 'Entries detected',
          count <= BigInt.one ? 'Fiche détectée' : 'Fiches détectées',
        );
}

class TransferBackButton extends StatelessWidget {
  const TransferBackButton({super.key, required this.onPressed});
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => IconButton(
    tooltip: transferText('Back', 'Précédent'),
    icon: const Icon(Icons.arrow_back_ios_new_rounded),
    onPressed: onPressed,
  );
}

class TransferPage extends StatelessWidget {
  const TransferPage({
    super.key,
    required this.title,
    required this.caption,
    required this.action,
    required this.onAction,
    this.count,
    this.icon,
    this.children = const [],
    this.secondary,
    this.onCancel,
    this.onBack,
    this.busy = false,
    this.compact = false,
  });
  final String title;
  final String caption;
  final String action;
  final BigInt? count;
  final IconData? icon;
  final List<Widget> children;
  final VoidCallback? onCancel;
  final VoidCallback? onBack;
  final VoidCallback? onAction;
  final Widget? secondary;
  final bool busy;
  final bool compact;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final colors = theme.colorScheme;
    final success = icon == Icons.check_rounded;
    final tint = success
        ? (theme.brightness == Brightness.dark
              ? const Color(0xff47cd9a)
              : const Color(0xff087c55))
        : icon == Icons.warning_amber_rounded
        ? (theme.brightness == Brightness.dark
              ? const Color(0xffffc16b)
              : const Color(0xff954900))
        : colors.primary;
    return PopScope(
      canPop: !busy && onBack == null,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && !busy) onBack?.call();
      },
      child: Scaffold(
        backgroundColor: colors.surfaceContainerLow,
        appBar: onBack == null
            ? null
            : AppBar(
                backgroundColor: colors.surfaceContainerLow,
                leading: TransferBackButton(onPressed: onBack!),
                title: Text(title),
                actions: [
                  if (onCancel != null)
                    TextButton(
                      onPressed: onCancel,
                      child: Text(transferText('Cancel', 'Annuler')),
                    ),
                ],
              ),
        body: SafeArea(
          child: Center(
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 480),
              child: Column(
                children: [
                  Expanded(
                    child: CustomScrollView(
                      slivers: [
                        SliverFillRemaining(
                          hasScrollBody: false,
                          child: Padding(
                            padding: const EdgeInsets.fromLTRB(20, 6, 20, 20),
                            child: Column(
                              crossAxisAlignment: CrossAxisAlignment.stretch,
                              children: [
                                if (onBack == null)
                                  Row(
                                    children: [
                                      if (onCancel != null)
                                        TextButton(
                                          onPressed: busy ? null : onCancel,
                                          child: Text(
                                            transferText('Cancel', 'Annuler'),
                                          ),
                                        ),
                                      Expanded(
                                        child: Padding(
                                          padding: const EdgeInsets.symmetric(
                                            vertical: 14,
                                          ),
                                          child: Text(
                                            title,
                                            textAlign: TextAlign.center,
                                            style: theme.textTheme.titleMedium
                                                ?.copyWith(
                                                  fontWeight: FontWeight.w600,
                                                ),
                                          ),
                                        ),
                                      ),
                                      if (onCancel != null &&
                                          MediaQuery.sizeOf(context).width >
                                              370)
                                        const SizedBox(width: 64),
                                    ],
                                  ),
                                SizedBox(height: compact ? 8 : 38),
                                if (icon == null)
                                  Row(
                                    mainAxisAlignment: MainAxisAlignment.center,
                                    children: [
                                      DecoratedBox(
                                        decoration: BoxDecoration(
                                          color: colors.surface,
                                          borderRadius: BorderRadius.circular(
                                            17,
                                          ),
                                        ),
                                        child: Padding(
                                          padding: const EdgeInsets.all(14),
                                          child: Icon(
                                            Icons.key_rounded,
                                            size: 36,
                                            color: tint,
                                          ),
                                        ),
                                      ),
                                      Padding(
                                        padding: const EdgeInsets.symmetric(
                                          horizontal: 14,
                                        ),
                                        child: Icon(
                                          Icons.east_rounded,
                                          color: tint,
                                          size: 32,
                                        ),
                                      ),
                                      ClipRRect(
                                        borderRadius: BorderRadius.circular(16),
                                        child: Image.asset(
                                          'assets/localvault.png',
                                          width: 64,
                                          height: 64,
                                        ),
                                      ),
                                    ],
                                  )
                                else
                                  CircleAvatar(
                                    radius: compact ? 28 : 38,
                                    backgroundColor: tint.withValues(
                                      alpha: .12,
                                    ),
                                    child: Icon(
                                      icon,
                                      size: compact ? 34 : 46,
                                      color: tint,
                                    ),
                                  ),
                                SizedBox(height: compact ? 12 : 22),
                                Semantics(
                                  header: true,
                                  child: Column(
                                    children: [
                                      if (count != null)
                                        Text(
                                          '$count',
                                          style: theme.textTheme.displayLarge
                                              ?.copyWith(
                                                fontWeight: FontWeight.w700,
                                                letterSpacing: -1.6,
                                              ),
                                        ),
                                      Text(
                                        caption,
                                        textAlign: TextAlign.center,
                                        style: theme.textTheme.titleLarge
                                            ?.copyWith(
                                              fontWeight: FontWeight.w600,
                                            ),
                                      ),
                                    ],
                                  ),
                                ),
                                SizedBox(height: compact ? 14 : 30),
                                ...children,
                              ],
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                  Padding(
                    padding: const EdgeInsets.fromLTRB(20, 6, 20, 16),
                    child: Column(
                      mainAxisSize: MainAxisSize.min,
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        ?secondary,
                        FilledButton(
                          style: FilledButton.styleFrom(
                            minimumSize: const Size.fromHeight(54),
                            shape: RoundedRectangleBorder(
                              borderRadius: BorderRadius.circular(16),
                            ),
                          ),
                          onPressed: busy ? null : onAction,
                          child: busy
                              ? const CircularProgressIndicator.adaptive()
                              : Text(action, textAlign: TextAlign.center),
                        ),
                      ],
                    ),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}

class TransferGroup extends StatelessWidget {
  const TransferGroup(this.rows, {super.key});
  final List<Widget> rows;
  @override
  Widget build(BuildContext context) => Card(
    color: Theme.of(context).colorScheme.surface,
    clipBehavior: Clip.antiAlias,
    margin: const EdgeInsets.only(bottom: 12),
    child: Column(
      children: [
        for (final (index, row) in rows.indexed) ...[
          if (index > 0) const Divider(height: 1, indent: 54),
          row,
        ],
      ],
    ),
  );
}

class TransferRow extends StatelessWidget {
  const TransferRow(this.icon, this.label, {super.key, this.value, this.open});
  final IconData icon;
  final String label;
  final String? value;
  final VoidCallback? open;
  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return InkWell(
      onTap: open,
      child: ConstrainedBox(
        constraints: const BoxConstraints(minHeight: 60),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
          child: Row(
            children: [
              Icon(icon, color: theme.colorScheme.primary, size: 22),
              const SizedBox(width: 12),
              Expanded(
                child: Wrap(
                  alignment: WrapAlignment.spaceBetween,
                  crossAxisAlignment: WrapCrossAlignment.center,
                  spacing: 10,
                  runSpacing: 4,
                  children: [
                    Text(label, style: theme.textTheme.bodyLarge),
                    if (value != null)
                      Text(
                        value!,
                        style: theme.textTheme.bodyMedium?.copyWith(
                          color: theme.colorScheme.onSurfaceVariant,
                        ),
                      ),
                  ],
                ),
              ),
              if (open != null)
                const Padding(
                  padding: EdgeInsets.only(left: 4),
                  child: Icon(Icons.chevron_right_rounded, size: 20),
                ),
            ],
          ),
        ),
      ),
    );
  }
}

class TransferNote extends StatelessWidget {
  const TransferNote(this.text, {super.key});
  final String text;
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(10, 0, 10, 12),
    child: Text(
      text,
      style: Theme.of(context).textTheme.bodyMedium
          ?.copyWith(color: Theme.of(context).colorScheme.onSurfaceVariant),
    ),
  );
}

class TransferResultPage extends StatefulWidget {
  const TransferResultPage({
    super.key,
    required this.count,
    required this.caption,
    required this.details,
    this.note,
    this.onBackup,
    this.sync,
    this.summary,
    this.partial = false,
  });
  final BigInt count;
  final String caption;
  final String? note;
  final List<Widget> details;
  final Future<String?> Function()? onBackup;
  final Future<bool>? sync;
  final Widget? summary;
  final bool partial;
  @override
  State<TransferResultPage> createState() => _TransferResultPageState();
}

class _TransferResultPageState extends State<TransferResultPage> {
  final _backupStatus = ValueNotifier<String?>(null);

  @override
  void dispose() {
    _backupStatus.dispose();
    super.dispose();
  }

  Future<void> _configure() async {
    final status = await widget.onBackup!();
    if (mounted && status != null) _backupStatus.value = status;
  }

  Widget _backupRow() => ValueListenableBuilder<String?>(
    valueListenable: _backupStatus,
    builder: (_, status, _) => TransferRow(
      status == null ? Icons.shield_outlined : Icons.check_circle_outline,
      status ?? transferText('Set up backup', 'Configurer la sauvegarde'),
      open: status == null ? _configure : null,
    ),
  );

  void _showDetails() {
    Navigator.of(context).push(
      MaterialPageRoute<void>(
        builder: (ctx) {
          final background = Theme.of(ctx).colorScheme.surfaceContainerLow;
          return Scaffold(
            backgroundColor: background,
            appBar: AppBar(
              backgroundColor: background,
              leading: TransferBackButton(onPressed: () => Navigator.pop(ctx)),
              title: Text(transferText('Import details', 'Détail de l’import')),
            ),
            body: SafeArea(
              child: Align(
                alignment: Alignment.topCenter,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 480),
                  child: ListView(
                    padding: const EdgeInsets.all(20),
                    children: [
                      TransferGroup(widget.details),
                      if (widget.onBackup != null)
                        TransferGroup([_backupRow()]),
                    ],
                  ),
                ),
              ),
            ),
          );
        },
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    const text = transferText;
    return TransferPage(
      title: widget.summary == null
          ? text('Import complete', 'Import terminé')
          : text('Import summary', 'Bilan de l’import'),
      caption: widget.summary != null
          ? widget.caption
          : widget.count == BigInt.zero
          ? text(
              'No entries created or updated',
              'Aucune fiche créée ou modifiée',
            )
          : widget.caption,
      count: widget.summary != null || widget.count == BigInt.zero
          ? null
          : widget.count,
      icon: widget.partial
          ? Icons.warning_amber_rounded
          : widget.note == null
          ? Icons.check_rounded
          : Icons.info_outline,
      compact: widget.summary != null,
      secondary: widget.summary != null && widget.details.isNotEmpty
          ? TextButton(
              onPressed: _showDetails,
              child: Text(text('View details', 'Voir le détail')),
            )
          : null,
      action: text('Done', 'Terminer'),
      onAction: () => Navigator.pop(context),
      children: [
        ?widget.summary,
        if (widget.note != null) TransferNote(widget.note!),
        if (widget.sync != null)
          FutureBuilder<bool>(
            future: widget.sync,
            builder: (_, state) => state.data == false
                ? TransferNote(
                    text(
                      'Saved on this iPhone. Sync pending.',
                      'Enregistré sur cet iPhone. Synchronisation en attente.',
                    ),
                  )
                : const SizedBox.shrink(),
          ),
        if (widget.summary == null || widget.onBackup != null)
          TransferGroup([
            if (widget.summary == null && widget.details.isNotEmpty)
              TransferRow(
                Icons.format_list_bulleted_rounded,
                text('View details', 'Voir le détail'),
                open: _showDetails,
              ),
            if (widget.onBackup != null) _backupRow(),
          ]),
      ],
    );
  }
}

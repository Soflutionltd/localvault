import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';

class NewItemSelection {
  final ItemTemplate template;
  final String? prefilledTitle;
  final String? prefilledUrl;

  const NewItemSelection({
    required this.template,
    this.prefilledTitle,
    this.prefilledUrl,
  });
}

enum MigrationChoice { import1Pux, importCxf }

/// 1Password-style "Nouvel élément" modal rendered in LocalVault's visual design.
Future<NewItemSelection?> showNewItemSheet(
  BuildContext context, {
  VoidCallback? onImport1Pux,
  VoidCallback? onImportCxf,
}) {
  return showModalBottomSheet<NewItemSelection>(
    context: context,
    isScrollControlled: true,
    useSafeArea: true,
    backgroundColor: Colors.transparent,
    builder: (ctx) => _NewItemSheetBody(
      onImport1Pux: onImport1Pux,
      onImportCxf: onImportCxf,
    ),
  );
}

class _NewItemSheetBody extends StatefulWidget {
  final VoidCallback? onImport1Pux;
  final VoidCallback? onImportCxf;

  const _NewItemSheetBody({
    this.onImport1Pux,
    this.onImportCxf,
  });

  @override
  State<_NewItemSheetBody> createState() => _NewItemSheetBodyState();
}

class _NewItemSheetBodyState extends State<_NewItemSheetBody> {
  final _searchCtrl = TextEditingController();
  String _query = '';

  @override
  void dispose() {
    _searchCtrl.dispose();
    super.dispose();
  }

  String _normalize(String s) => s
      .toLowerCase()
      .replaceAll(RegExp(r'[éèêë]'), 'e')
      .replaceAll(RegExp(r'[àâä]'), 'a')
      .replaceAll(RegExp(r'[îï]'), 'i')
      .replaceAll(RegExp(r'[ôö]'), 'o')
      .replaceAll(RegExp(r'[ùûü]'), 'u')
      .replaceAll('ç', 'c');

  String _inferUrlFromQuery(String q) {
    final trimmed = q.trim();
    if (trimmed.contains('://')) return trimmed;
    if (RegExp(r'^[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}').hasMatch(trimmed)) {
      return 'https://$trimmed';
    }
    return '';
  }

  String _inferTitleFromQuery(String q) {
    var s = q.trim();
    s = s.replaceFirst(RegExp(r'^https?://', caseSensitive: false), '');
    s = s.replaceFirst(RegExp(r'^www\.', caseSensitive: false), '');
    final slash = s.indexOf('/');
    if (slash > 0) s = s.substring(0, slash);
    if (s.isEmpty) return q.trim();
    return '${s[0].toUpperCase()}${s.substring(1)}';
  }

  Future<void> _openMigrationChoices() async {
    final choice = await showModalBottomSheet<MigrationChoice>(
      context: context,
      showDragHandle: true,
      builder: (ctx) => SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(16, 4, 16, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Migrer vos données sur LocalVault',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 6),
              Text(
                'Importez vos coffres et passkeys directement sur cet appareil, sans passer par un serveur.',
                style: TextStyle(
                  fontSize: 13,
                  color: Theme.of(ctx).colorScheme.onSurfaceVariant,
                ),
              ),
              const SizedBox(height: 14),
              Card(
                child: Column(
                  children: [
                    ListTile(
                      leading: Icon(
                        Icons.file_upload_outlined,
                        color: Theme.of(ctx).colorScheme.primary,
                      ),
                      title: const Text(
                        'Importer depuis 1Password (.1pux)',
                        style: TextStyle(fontWeight: FontWeight.w600),
                      ),
                      subtitle: const Text('Coffres, identifiants, cartes, notes, codes 2FA'),
                      trailing: const Icon(Icons.chevron_right_rounded),
                      onTap: () => Navigator.of(ctx).pop(MigrationChoice.import1Pux),
                    ),
                    const Divider(height: 1, indent: 56),
                    ListTile(
                      leading: const Icon(Icons.key_rounded, color: Color(0xFF6852D6)),
                      title: const Text(
                        'Importer des passkeys (1Password iOS / CXF)',
                        style: TextStyle(fontWeight: FontWeight.w600),
                      ),
                      subtitle: const Text('Transfert direct iOS 26+ ou fichier .cxf'),
                      trailing: const Icon(Icons.chevron_right_rounded),
                      onTap: () => Navigator.of(ctx).pop(MigrationChoice.importCxf),
                    ),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
    if (!mounted || choice == null) return;
    Navigator.of(context).pop();
    if (choice == MigrationChoice.import1Pux) {
      widget.onImport1Pux?.call();
    } else if (choice == MigrationChoice.importCxf) {
      widget.onImportCxf?.call();
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF111216) : const Color(0xFFF3F4F6);
    final cardBg = isDark ? const Color(0xFF1C1E24) : Colors.white;
    final normQ = _normalize(_query.trim());

    final matchingTemplates = normQ.isEmpty
        ? kItemTemplates
        : kItemTemplates.where((t) {
            return _normalize(t.label).contains(normQ) ||
                _normalize(t.group).contains(normQ);
          }).toList();

    final featured = kFeaturedItemTemplates;
    final loginTemplate = kItemTemplates.first;

    return FractionallySizedBox(
      heightFactor: 0.94,
      child: ClipRRect(
        borderRadius: const BorderRadius.vertical(top: Radius.circular(24)),
        child: Scaffold(
          backgroundColor: bg,
          body: Column(
            children: [
              // Drag handle
              Padding(
                padding: const EdgeInsets.only(top: 10, bottom: 4),
                child: Container(
                  width: 38,
                  height: 4,
                  decoration: BoxDecoration(
                    color: scheme.outlineVariant,
                    borderRadius: BorderRadius.circular(999),
                  ),
                ),
              ),
              // Header bar: Title + "Terminé" pill
              Padding(
                padding: const EdgeInsets.fromLTRB(18, 6, 14, 10),
                child: Row(
                  children: [
                    const SizedBox(width: 68),
                    const Expanded(
                      child: Text(
                        'Nouvel élément',
                        textAlign: TextAlign.center,
                        style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                      ),
                    ),
                    Material(
                      color: isDark ? const Color(0xFF23262F) : Colors.white,
                      borderRadius: BorderRadius.circular(999),
                      child: InkWell(
                        borderRadius: BorderRadius.circular(999),
                        onTap: () => Navigator.of(context).pop(),
                        child: Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 7),
                          child: Text(
                            'Terminé',
                            style: TextStyle(
                              fontSize: 14,
                              fontWeight: FontWeight.w600,
                              color: scheme.primary,
                            ),
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
              ),
              // Search bar
              Padding(
                padding: const EdgeInsets.fromLTRB(16, 0, 16, 10),
                child: TextField(
                  controller: _searchCtrl,
                  onChanged: (v) => setState(() => _query = v),
                  textInputAction: TextInputAction.search,
                  decoration: InputDecoration(
                    hintText: 'Rechercher un site Internet ou une catégorie…',
                    prefixIcon: const Icon(Icons.search_rounded, size: 20),
                    suffixIcon: _query.isNotEmpty
                        ? IconButton(
                            icon: const Icon(Icons.close_rounded, size: 18),
                            onPressed: () {
                              _searchCtrl.clear();
                              setState(() => _query = '');
                            },
                          )
                        : null,
                    filled: true,
                    fillColor: cardBg,
                    contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                    border: OutlineInputBorder(
                      borderRadius: BorderRadius.circular(14),
                      borderSide: BorderSide.none,
                    ),
                  ),
                ),
              ),
              Expanded(
                child: ListView(
                  keyboardDismissBehavior: ScrollViewKeyboardDismissBehavior.onDrag,
                  padding: const EdgeInsets.fromLTRB(16, 2, 16, 28),
                  children: [
                    if (normQ.isNotEmpty) ...[
                      // Instant "Create Login for <query>" shortcut
                      Container(
                        decoration: BoxDecoration(
                          color: cardBg,
                          borderRadius: BorderRadius.circular(14),
                        ),
                        child: ListTile(
                          leading: Container(
                            width: 36,
                            height: 36,
                            decoration: BoxDecoration(
                              color: scheme.primary.withValues(alpha: 0.14),
                              borderRadius: BorderRadius.circular(10),
                            ),
                            child: Icon(Icons.add_link_rounded, color: scheme.primary, size: 20),
                          ),
                          title: Text(
                            'Créer une connexion pour « ${_inferTitleFromQuery(_query)} »',
                            style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 14.5),
                          ),
                          subtitle: _inferUrlFromQuery(_query).isNotEmpty
                              ? Text(_inferUrlFromQuery(_query), style: const TextStyle(fontSize: 12.5))
                              : const Text('Pré-remplit le titre dans une nouvelle fiche Connexion', style: TextStyle(fontSize: 12.5)),
                          trailing: const Icon(Icons.chevron_right_rounded),
                          onTap: () => Navigator.of(context).pop(
                            NewItemSelection(
                              template: loginTemplate,
                              prefilledTitle: _inferTitleFromQuery(_query),
                              prefilledUrl: _inferUrlFromQuery(_query),
                            ),
                          ),
                        ),
                      ),
                      const SizedBox(height: 14),
                    ],
                    if (normQ.isEmpty) ...[
                      // 2x3 Featured Quick Grid
                      GridView.builder(
                        shrinkWrap: true,
                        physics: const NeverScrollableScrollPhysics(),
                        itemCount: featured.length,
                        gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                          crossAxisCount: 2,
                          mainAxisSpacing: 10,
                          crossAxisSpacing: 10,
                          childAspectRatio: 2.35,
                        ),
                        itemBuilder: (_, idx) {
                          final tpl = featured[idx];
                          return Material(
                            color: cardBg,
                            borderRadius: BorderRadius.circular(14),
                            child: InkWell(
                              borderRadius: BorderRadius.circular(14),
                              onTap: () => Navigator.of(context).pop(
                                NewItemSelection(template: tpl),
                              ),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
                                child: Row(
                                  children: [
                                    Container(
                                      width: 34,
                                      height: 34,
                                      decoration: BoxDecoration(
                                        color: tpl.color.withValues(alpha: 0.14),
                                        borderRadius: BorderRadius.circular(10),
                                      ),
                                      child: Icon(tpl.icon, color: tpl.color, size: 19),
                                    ),
                                    const SizedBox(width: 10),
                                    Expanded(
                                      child: Text(
                                        tpl.label,
                                        maxLines: 2,
                                        overflow: TextOverflow.ellipsis,
                                        style: const TextStyle(
                                          fontSize: 13.5,
                                          fontWeight: FontWeight.w600,
                                          height: 1.2,
                                        ),
                                      ),
                                    ),
                                    Icon(
                                      Icons.add_rounded,
                                      size: 18,
                                      color: scheme.onSurfaceVariant,
                                    ),
                                  ],
                                ),
                              ),
                            ),
                          );
                        },
                      ),
                      const SizedBox(height: 16),
                    ],
                    // Grouped sections
                    for (final group in kItemTemplateGroups) ...[
                      Builder(
                        builder: (_) {
                          final groupItems = matchingTemplates
                              .where((t) => t.group == group)
                              .toList();
                          if (groupItems.isEmpty) return const SizedBox.shrink();
                          return Column(
                            crossAxisAlignment: CrossAxisAlignment.stretch,
                            children: [
                              Padding(
                                padding: const EdgeInsets.fromLTRB(6, 4, 6, 6),
                                child: Text(
                                  group,
                                  style: TextStyle(
                                    fontSize: 13,
                                    fontWeight: FontWeight.w700,
                                    color: scheme.onSurfaceVariant,
                                  ),
                                ),
                              ),
                              Container(
                                decoration: BoxDecoration(
                                  color: cardBg,
                                  borderRadius: BorderRadius.circular(14),
                                ),
                                child: Column(
                                  children: [
                                    for (var i = 0; i < groupItems.length; i++) ...[
                                      if (i > 0)
                                        Divider(
                                          height: 1,
                                          indent: 58,
                                          color: scheme.outlineVariant.withValues(alpha: 0.45),
                                        ),
                                      ListTile(
                                        dense: true,
                                        contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 3),
                                        leading: Container(
                                          width: 32,
                                          height: 32,
                                          decoration: BoxDecoration(
                                            color: groupItems[i].color.withValues(alpha: 0.14),
                                            borderRadius: BorderRadius.circular(9),
                                          ),
                                          child: Icon(
                                            groupItems[i].icon,
                                            color: groupItems[i].color,
                                            size: 18,
                                          ),
                                        ),
                                        title: Text(
                                          groupItems[i].label,
                                          style: const TextStyle(
                                            fontSize: 15,
                                            fontWeight: FontWeight.w500,
                                          ),
                                        ),
                                        trailing: Icon(
                                          Icons.add_rounded,
                                          size: 20,
                                          color: scheme.onSurfaceVariant,
                                        ),
                                        onTap: () => Navigator.of(context).pop(
                                          NewItemSelection(template: groupItems[i]),
                                        ),
                                      ),
                                    ],
                                  ],
                                ),
                              ),
                              const SizedBox(height: 14),
                            ],
                          );
                        },
                      ),
                    ],
                    if (normQ.isEmpty) ...[
                      const SizedBox(height: 4),
                      Center(
                        child: TextButton.icon(
                          onPressed: _openMigrationChoices,
                          icon: const Icon(Icons.swap_horiz_rounded, size: 19),
                          label: const Text(
                            'Migrer vos données sur LocalVault',
                            style: TextStyle(fontWeight: FontWeight.w600),
                          ),
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

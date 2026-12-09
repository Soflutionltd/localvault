import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/item_detail_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';

/// Full-screen search with bottom search bar right above the iOS keyboard (1Password iOS style).
class SearchScreen extends StatefulWidget {
  final String scopeLabel;
  final List<MobileVault> vaults;

  const SearchScreen({
    super.key,
    required this.scopeLabel,
    required this.vaults,
  });

  @override
  State<SearchScreen> createState() => _SearchScreenState();
}

class _SearchScreenState extends State<SearchScreen> {
  final _ctrl = TextEditingController();
  final _focus = FocusNode();
  List<MobileItemSummary> _results = [];
  bool _searching = false;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _focus.requestFocus();
    });
  }

  @override
  void dispose() {
    _ctrl.dispose();
    _focus.dispose();
    super.dispose();
  }

  Future<void> _runSearch(String query) async {
    final q = query.trim();
    if (q.isEmpty) {
      setState(() {
        _results = [];
        _searching = false;
      });
      return;
    }
    setState(() => _searching = true);
    try {
      final hits = await searchItems(query: q);
      if (!mounted) return;
      setState(() {
        _results = hits;
        _searching = false;
      });
    } catch (_) {
      if (mounted) setState(() => _searching = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final query = _ctrl.text.trim();

    return Scaffold(
      resizeToAvoidBottomInset: true,
      backgroundColor: isDark ? const Color(0xFF111216) : Colors.white,
      body: SafeArea(
        child: Column(
          children: [
            Expanded(
              child: query.isEmpty
                  ? Center(
                      child: Padding(
                        padding: const EdgeInsets.symmetric(horizontal: 36),
                        child: Column(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            Icon(Icons.search_rounded, size: 60, color: scheme.onSurfaceVariant.withValues(alpha: 0.45)),
                            const SizedBox(height: 14),
                            Text(
                              'Rechercher',
                              style: Theme.of(context).textTheme.headlineSmall?.copyWith(
                                    fontWeight: FontWeight.w700,
                                    color: scheme.onSurfaceVariant,
                                  ),
                            ),
                            const SizedBox(height: 8),
                            Text(
                              'Recherchez un élément, une catégorie, un coffre ou un tag.',
                              textAlign: TextAlign.center,
                              style: TextStyle(fontSize: 15, color: scheme.onSurfaceVariant),
                            ),
                          ],
                        ),
                      ),
                    )
                  : _searching
                      ? const Center(child: CircularProgressIndicator())
                      : _results.isEmpty
                          ? Center(
                              child: Text(
                                'Aucun résultat pour « $query »',
                                style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 15),
                              ),
                            )
                          : ListView.separated(
                              padding: const EdgeInsets.fromLTRB(16, 12, 16, 12),
                              itemCount: _results.length,
                              separatorBuilder: (_, _) => const SizedBox(height: 8),
                              itemBuilder: (_, idx) {
                                final item = _results[idx];
                                final cat = categoryMetaOf(item.kind);
                                return Card(
                                  child: ListTile(
                                    leading: Container(
                                      width: 40,
                                      height: 40,
                                      decoration: BoxDecoration(
                                        color: cat.color.withValues(alpha: 0.14),
                                        borderRadius: BorderRadius.circular(11),
                                      ),
                                      child: Icon(cat.icon, color: cat.color, size: 20),
                                    ),
                                    title: Text(
                                      item.title,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: const TextStyle(fontWeight: FontWeight.w600),
                                    ),
                                    subtitle: Text(
                                      item.username.isNotEmpty
                                          ? item.username
                                          : (item.urls.isNotEmpty ? item.urls.first : cat.label),
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                    ),
                                    trailing: Icon(Icons.chevron_right_rounded, color: scheme.onSurfaceVariant),
                                    onTap: () async {
                                      await Navigator.of(context).push(
                                        MaterialPageRoute(
                                          builder: (_) => ItemDetailScreen(
                                            itemId: item.id,
                                            vaults: widget.vaults,
                                          ),
                                        ),
                                      );
                                      if (mounted && _ctrl.text.trim().isNotEmpty) {
                                        _runSearch(_ctrl.text);
                                      }
                                    },
                                  ),
                                );
                              },
                            ),
            ),

            // Bottom floating search bar pinned directly above the keyboard
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 8, 16, 10),
              child: Row(
                children: [
                  Expanded(
                    child: Container(
                      decoration: BoxDecoration(
                        color: isDark ? const Color(0xFF1C1E24) : const Color(0xFFF3F4F6),
                        borderRadius: BorderRadius.circular(28),
                        border: Border.all(
                          color: isDark ? Colors.white12 : Colors.black.withValues(alpha: 0.08),
                        ),
                      ),
                      child: TextField(
                        controller: _ctrl,
                        focusNode: _focus,
                        textInputAction: TextInputAction.search,
                        onChanged: _runSearch,
                        decoration: InputDecoration(
                          filled: false,
                          border: InputBorder.none,
                          enabledBorder: InputBorder.none,
                          focusedBorder: InputBorder.none,
                          prefixIcon: Icon(Icons.search_rounded, color: scheme.onSurfaceVariant),
                          hintText: 'Rechercher dans ${widget.scopeLabel}',
                          contentPadding: const EdgeInsets.symmetric(horizontal: 14, vertical: 13),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 10),
                  Material(
                    color: isDark ? const Color(0xFF1C1E24) : Colors.white,
                    shape: CircleBorder(
                      side: BorderSide(
                        color: isDark ? Colors.white12 : Colors.black.withValues(alpha: 0.1),
                      ),
                    ),
                    elevation: 1,
                    child: InkWell(
                      customBorder: const CircleBorder(),
                      onTap: () => Navigator.of(context).pop(),
                      child: const SizedBox(
                        width: 48,
                        height: 48,
                        child: Icon(Icons.close_rounded, size: 22),
                      ),
                    ),
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

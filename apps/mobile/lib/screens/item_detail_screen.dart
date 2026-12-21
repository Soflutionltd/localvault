import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/widgets/vault_icon.dart';
import 'package:mobile/widgets/item_history.dart';
import 'package:mobile/widgets/activity_labels.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/password_tools.dart';
import 'package:mobile/utils/recovery_codes.dart';
import 'package:mobile/widgets/brand_badge.dart';
import 'package:qr_flutter/qr_flutter.dart';

class ItemDetailScreen extends StatefulWidget {
  final String itemId;
  final List<MobileVault> vaults;
  final bool showWebsiteIcons;
  final MobileAccount? activeAccount;
  final Map<String, VaultCustomMeta> vaultMeta;

  const ItemDetailScreen({
    super.key,
    required this.itemId,
    required this.vaults,
    this.showWebsiteIcons = true,
    this.activeAccount,
    this.vaultMeta = const {},
  });

  @override
  State<ItemDetailScreen> createState() => _ItemDetailScreenState();
}

class _ItemDetailScreenState extends State<ItemDetailScreen> {
  MobileItemDetail? _item;
  bool _loading = true;
  String? _error;
  String? _usageJson;
  int _usageRequest = 0;
  bool _revealPassword = false;
  bool _revealRecoveryCodes = false;
  final Set<int> _revealedFields = <int>{};
  Set<String> _pinnedFieldKeys = <String>{};
  List<String> _customKeys = const [];
  String? _copiedFieldKey;
  Timer? _copiedHighlightTimer;
  String? _totpCode;
  int _totpSeconds = 0;
  int _totpPeriod = 30;
  Timer? _totpTimer;

  @override
  void initState() {
    super.initState();
    _load();
  }

  @override
  void dispose() {
    _totpTimer?.cancel();
    _copiedHighlightTimer?.cancel();
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final detail = await getItem(itemId: widget.itemId);
      final pinned = await BiometricStore.readPinnedFields();
      final pinnedKeys = pinned
          .where((p) => p.itemId == widget.itemId)
          .map((p) => p.fieldKey)
          .toSet();
      if (!mounted) return;
      setState(() {
        _item = detail;
        _customKeys = PinnedFieldRef.customKeys(detail.customFields);
        _usageJson = detail.usageJson;
        _usageRequest++;
        _pinnedFieldKeys = pinnedKeys;
        _totpCode = detail.totpCode;
        _totpSeconds = detail.totpSeconds.toInt();
        _totpPeriod = detail.totpPeriod.toInt() > 0 ? detail.totpPeriod.toInt() : 30;
        _loading = false;
      });
      _startTotpTicker();
    } catch (err) {
      if (!mounted) return;
      setState(() {
        _error = err.toString();
        _loading = false;
      });
    }
  }

  void _startTotpTicker() {
    _totpTimer?.cancel();
    if (_item?.totpUri == null || _item!.totpUri!.isEmpty) return;
    _totpTimer = Timer.periodic(const Duration(seconds: 1), (_) async {
      if (!mounted || _item == null) return;
      if (_totpSeconds > 1) {
        setState(() => _totpSeconds -= 1);
      } else {
        try {
          final fresh = await getTotp(itemId: _item!.id);
          if (!mounted) return;
          setState(() {
            _totpCode = fresh.code;
            _totpSeconds = fresh.secondsRemaining.toInt();
            _totpPeriod = fresh.period.toInt() > 0 ? fresh.period.toInt() : 30;
          });
        } catch (_) {}
      }
    });
  }

  Future<void> _recordUsage(MobileItemDetail? item, {bool copied = false}) async {
    if (item == null || !identical(item, _item)) return;
    final request = ++_usageRequest;
    try {
      final usage = await recordFieldUsage(accountId: item.sourceAccountId,
          itemId: item.id, vaultId: item.vaultId, copied: copied);
      if (mounted && _usageRequest == request) setState(() => _usageJson = usage);
    } catch (_) {
      if (mounted && _usageRequest == request) {
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(activityText('Local activity unavailable.'))));
      }
    }
  }

  Future<void> _copy(String value, String label, {String? fieldKey}) async {
    final item = _item;
    await BiometricStore.copySecretWithAutoClear(value);
    unawaited(_recordUsage(item, copied: true));
    HapticFeedback.lightImpact();
    if (!mounted) return;
    if (fieldKey != null) {
      _copiedHighlightTimer?.cancel();
      setState(() => _copiedFieldKey = fieldKey);
      _copiedHighlightTimer = Timer(const Duration(milliseconds: 1600), () {
        if (mounted && _copiedFieldKey == fieldKey) {
          setState(() => _copiedFieldKey = null);
        }
      });
    } else {
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(
          content: Text('$label copié'),
          duration: const Duration(seconds: 2),
          behavior: SnackBarBehavior.floating,
        ),
      );
    }
  }

  Future<void> _togglePinField({
    required String fieldKey,
    required String fieldLabel,
    required bool secret,
  }) async {
    final item = _item;
    if (item == null) return;
    final nowPinned = await BiometricStore.togglePinnedField(
      PinnedFieldRef(
        itemId: item.id,
        fieldKey: fieldKey,
        fieldLabel: fieldLabel,
        secret: secret,
      ),
    );
    if (!mounted) return;
    setState(() {
      if (nowPinned) {
        _pinnedFieldKeys.add(fieldKey);
      } else {
        _pinnedFieldKeys.remove(fieldKey);
      }
    });
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text(
          nowPinned
              ? '« $fieldLabel » épinglé sur l\'Accueil.'
              : '« $fieldLabel » retiré de l\'Accueil.',
        ),
        duration: const Duration(seconds: 2),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  void _showLargeType(String label, String text) {
    unawaited(_recordUsage(_item));
    showDialog<void>(
      context: context,
      builder: (ctx) => Dialog.fullscreen(
        backgroundColor: const Color(0xFF0E0E10),
        child: SafeArea(
          child: Padding(
            padding: const EdgeInsets.all(20),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        label,
                        style: const TextStyle(color: Colors.white, fontSize: 18, fontWeight: FontWeight.w600),
                      ),
                    ),
                    IconButton(
                      icon: const Icon(Icons.close, color: Colors.white),
                      onPressed: () => Navigator.of(ctx).pop(),
                    ),
                  ],
                ),
                const SizedBox(height: 24),
                Expanded(
                  child: SingleChildScrollView(
                    child: Wrap(
                      spacing: 8,
                      runSpacing: 10,
                      children: [
                        for (var i = 0; i < text.length; i++)
                          _LargeCharCell(char: text[i], index: i + 1),
                      ],
                    ),
                  ),
                ),
                const Text(
                  'Lettres en blanc · chiffres en bleu · symboles en ambre',
                  textAlign: TextAlign.center,
                  style: TextStyle(color: Colors.white54, fontSize: 12),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  bool _isCardNumber(MobileCustomField field) {
    return _item?.kind == 'card' &&
        RegExp(r'num[eé]ro|card\s*number', caseSensitive: false).hasMatch(field.name);
  }

  String _maskCard(String value) {
    final digits = value.replaceAll(RegExp(r'\D'), '');
    if (digits.length < 4) return '••••';
    return '•••• •••• •••• ${digits.substring(digits.length - 4)}';
  }

  String _formatTotp(String code) {
    if (code.length == 6) return '${code.substring(0, 3)} ${code.substring(3)}';
    return code;
  }

  String _vaultNameFor(String vaultId) {
    for (final v in widget.vaults) {
      if (v.id == vaultId) return v.name;
    }
    return 'Coffre';
  }

  Future<void> _openEdit() async {
    final item = _item;
    if (item == null) return;
    final saved = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemEditorScreen(
          vaults: widget.vaults,
          initialVaultId: item.vaultId,
          existing: item,
          activeAccount: widget.activeAccount,
          vaultMeta: widget.vaultMeta,
        ),
      ),
    );
    if (saved == true) {
      await _load();
    }
  }

  Future<void> _showMoveToVaultSheet(MobileItemDetail item) async {
    final otherVaults = widget.vaults.where((v) => v.id != item.vaultId).toList();
    if (otherVaults.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Créez un autre coffre pour déplacer cet élément.')),
      );
      return;
    }
    final targetId = await showModalBottomSheet<String>(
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
                'Déplacer vers un autre coffre',
                style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 10),
              for (final v in otherVaults)
                Builder(
                  builder: (_) {
                    return ListTile(
                      leading: VaultIcon(v.iconSlug, size: 36),
                      title: Text(v.name, style: const TextStyle(fontWeight: FontWeight.w600)),
                      subtitle: Text('${v.itemCount} élément(s)'),
                      trailing: const Icon(Icons.chevron_right_rounded),
                      onTap: () => Navigator.of(ctx).pop(v.id),
                    );
                  },
                ),
            ],
          ),
        ),
      ),
    );
    if (targetId == null || !mounted) return;
    try {
      await moveItemToVault(itemId: item.id, targetVaultId: targetId);
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Déplacé vers « ${_vaultNameFor(targetId)} ».')),
      );
      Navigator.of(context).pop(true);
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Déplacement impossible : $err')),
      );
    }
  }

  Future<void> _duplicateCurrentItem(MobileItemDetail item) async {
    try {
      await duplicateItem(itemId: item.id, targetVaultId: item.vaultId);
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Copie créée dans « ${_vaultNameFor(item.vaultId)} ».')),
      );
      Navigator.of(context).pop(true);
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Duplication impossible : $err')),
      );
    }
  }

  Future<void> _showMoveTotpSheet(MobileItemDetail source) async {
    List<MobileItemSummary> all;
    try {
      all = await listItems(vaultId: null, section: 'all');
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Impossible de lister les fiches : $err')),
      );
      return;
    }
    if (!mounted) return;
    final candidates = all.where((it) => it.id != source.id).toList();
    if (candidates.isEmpty) {
      ScaffoldMessenger.of(context).showSnackBar(
        const SnackBar(content: Text('Aucune autre fiche disponible dans ce compte.')),
      );
      return;
    }
    final hasRecovery = source.customFields.any(
      (f) => f.kind == 'recovery_codes' && f.value.trim().isNotEmpty,
    );

    final searchCtrl = TextEditingController();
    var query = '';
    var includeRecovery = hasRecovery;
    final picked = await showModalBottomSheet<({MobileItemSummary item, bool includeRecovery})>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setSheetState) {
          final scheme = Theme.of(ctx).colorScheme;
          final q = query.trim().toLowerCase();
          final filtered = candidates.where((it) {
            if (q.isEmpty) return true;
            final hay = '${it.title} ${it.username} ${it.urls.join(' ')}'.toLowerCase();
            return hay.contains(q);
          }).toList();

          return SafeArea(
            child: DraggableScrollableSheet(
              expand: false,
              initialChildSize: 0.78,
              maxChildSize: 0.94,
              builder: (_, scrollCtrl) => Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(18, 4, 18, 10),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const Text(
                          'Déplacer le code 2FA',
                          style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                        ),
                        const SizedBox(height: 4),
                        Text(
                          'Choisissez la fiche qui doit recevoir ce double facteur.',
                          style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                        ),
                        const SizedBox(height: 10),
                        TextField(
                          controller: searchCtrl,
                          decoration: const InputDecoration(
                            hintText: 'Rechercher un site ou un e-mail…',
                            prefixIcon: Icon(Icons.search_rounded),
                            isDense: true,
                          ),
                          onChanged: (v) => setSheetState(() => query = v),
                        ),
                        if (hasRecovery) ...[
                          const SizedBox(height: 4),
                          SwitchListTile.adaptive(
                            dense: true,
                            contentPadding: EdgeInsets.zero,
                            title: const Text(
                              'Déplacer aussi les codes de secours 2FA',
                              style: TextStyle(fontSize: 13.5),
                            ),
                            value: includeRecovery,
                            onChanged: (v) => setSheetState(() => includeRecovery = v),
                          ),
                        ],
                      ],
                    ),
                  ),
                  const Divider(height: 1),
                  Expanded(
                    child: filtered.isEmpty
                        ? Center(
                            child: Text(
                              'Aucune fiche correspondante.',
                              style: TextStyle(color: scheme.onSurfaceVariant),
                            ),
                          )
                        : ListView.separated(
                            controller: scrollCtrl,
                            itemCount: filtered.length,
                            separatorBuilder: (_, _) => const Divider(height: 1, indent: 68),
                            itemBuilder: (_, idx) {
                              final cand = filtered[idx];
                              return ListTile(
                                leading: ItemBrandBadge(
                                  kind: cand.kind,
                                  title: cand.title,
                                  urls: cand.urls,
                                  showWebsiteIcons: widget.showWebsiteIcons,
                                  size: 38,
                                  borderRadius: 10,
                                ),
                                title: Text(
                                  cand.title,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: const TextStyle(fontWeight: FontWeight.w600),
                                ),
                                subtitle: Text(
                                  cand.username.isEmpty ? 'Sans identifiant' : cand.username,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                ),
                                trailing: cand.hasTotp
                                    ? Container(
                                        padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 3),
                                        decoration: BoxDecoration(
                                          color: Colors.orange.withValues(alpha: 0.16),
                                          borderRadius: BorderRadius.circular(6),
                                        ),
                                        child: Text(
                                          'A déjà 2FA',
                                          style: TextStyle(
                                            fontSize: 11,
                                            fontWeight: FontWeight.w600,
                                            color: Colors.orange.shade800,
                                          ),
                                        ),
                                      )
                                    : const Icon(Icons.chevron_right_rounded),
                                onTap: () => Navigator.of(ctx).pop(
                                  (item: cand, includeRecovery: includeRecovery),
                                ),
                              );
                            },
                          ),
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );
    searchCtrl.dispose();
    if (picked == null || !mounted) return;

    var overwrite = false;
    if (picked.item.hasTotp) {
      final confirm = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Remplacer le code 2FA ?'),
          content: Text(
            '« ${picked.item.title} » possède déjà un code 2FA. Voulez-vous le remplacer par celui-ci ?',
          ),
          actions: [
            TextButton(onPressed: () => Navigator.of(ctx).pop(false), child: const Text('Annuler')),
            FilledButton(onPressed: () => Navigator.of(ctx).pop(true), child: const Text('Remplacer')),
          ],
        ),
      );
      if (confirm != true || !mounted) return;
      overwrite = true;
    }

    try {
      await moveTotpToItem(
        fromItemId: source.id,
        toItemId: picked.item.id,
        includeRecoveryCodes: picked.includeRecovery,
        overwriteTarget: overwrite,
      );
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Code 2FA déplacé vers « ${picked.item.title} ».')),
      );
      await _load();
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text(err.toString())),
      );
    }
  }

  @override
  Widget build(BuildContext context) {
    final item = _item;
    final scheme = Theme.of(context).colorScheme;

    return Scaffold(
      appBar: AppBar(
        title: Text(item?.title ?? 'Élément'),
        actions: [
          if (item != null && !item.deleted) ...[
            IconButton(
              icon: Icon(item.favorite ? Icons.star_rounded : Icons.star_outline_rounded),
              color: item.favorite ? Colors.amber : null,
              onPressed: () async {
                await toggleFavorite(itemId: item.id, favorite: !item.favorite);
                await _load();
              },
            ),
            IconButton(
              icon: const Icon(Icons.edit_outlined),
              onPressed: _openEdit,
            ),
            PopupMenuButton<String>(
              onSelected: (action) async {
                if (action == 'duplicate') {
                  await _duplicateCurrentItem(item);
                } else if (action == 'move_vault') {
                  await _showMoveToVaultSheet(item);
                } else if (action == 'move_totp') {
                  await _showMoveTotpSheet(item);
                } else if (action == 'archive') {
                  await archiveItem(itemId: item.id, archived: !item.archived);
                  if (context.mounted) Navigator.of(context).pop(true);
                } else if (action == 'delete') {
                  await deleteItem(itemId: item.id);
                  if (context.mounted) Navigator.of(context).pop(true);
                }
              },
              itemBuilder: (_) => [
                const PopupMenuItem(
                  value: 'duplicate',
                  child: ListTile(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    leading: Icon(Icons.copy_all_rounded, size: 20),
                    title: Text('Dupliquer'),
                  ),
                ),
                if (widget.vaults.length > 1)
                  const PopupMenuItem(
                    value: 'move_vault',
                    child: ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(Icons.drive_file_move_outlined, size: 20),
                      title: Text('Déplacer vers un coffre…'),
                    ),
                  ),
                if (item.totpUri != null && item.totpUri!.isNotEmpty)
                  const PopupMenuItem(
                    value: 'move_totp',
                    child: ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(Icons.phonelink_lock_rounded, size: 20),
                      title: Text('Déplacer le code 2FA'),
                    ),
                  ),
                PopupMenuItem(
                  value: 'archive',
                  child: ListTile(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    leading: Icon(
                      item.archived ? Icons.unarchive_outlined : Icons.archive_outlined,
                      size: 20,
                    ),
                    title: Text(item.archived ? 'Désarchiver' : 'Archiver'),
                  ),
                ),
                const PopupMenuItem(
                  value: 'delete',
                  child: ListTile(
                    dense: true,
                    contentPadding: EdgeInsets.zero,
                    leading: Icon(Icons.delete_outline_rounded, size: 20, color: Colors.red),
                    title: Text('Mettre à la corbeille', style: TextStyle(color: Colors.red)),
                  ),
                ),
              ],
            ),
          ],
        ],
      ),
      body: _loading
          ? const Center(child: CircularProgressIndicator())
          : _error != null || item == null
              ? Center(child: Text(_error ?? 'Élément introuvable'))
              : ListView(
                  padding: const EdgeInsets.fromLTRB(16, 8, 16, 36),
                  children: [
                    _buildHeader(item, scheme),
                    if (item.deleted) ...[
                      const SizedBox(height: 12),
                      _buildTrashActions(item),
                    ],
                    const SizedBox(height: 14),
                    _buildPrimaryFieldsCard(item),
                    if (_totpCode != null && _totpCode!.isNotEmpty) ...[
                      const SizedBox(height: 14),
                      _buildTotpCard(scheme),
                    ],
                    ..._buildRecoveryCodesSections(item, scheme),
                    ..._buildCustomFieldSections(item),
                    if (item.kind == 'wifi') ...[
                      const SizedBox(height: 14),
                      _buildWifiQrCard(item),
                    ],
                    if (item.notes.isNotEmpty) ...[
                      const SizedBox(height: 14),
                      Card(
                        child: Padding(
                          padding: const EdgeInsets.all(14),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text('Remarques', style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant)),
                              const SizedBox(height: 6),
                              SelectableText(item.notes),
                            ],
                          ),
                        ),
                      ),
                    ],
                    if (item.tags.isNotEmpty) ...[
                      const SizedBox(height: 14),
                      Wrap(
                        spacing: 8,
                        runSpacing: 8,
                        children: item.tags
                            .map((t) => Chip(label: Text(t), visualDensity: VisualDensity.compact))
                            .toList(),
                      ),
                    ],
                    const SizedBox(height: 18),
                    _buildFooterMeta(item, scheme),
                  ],
                ),
    );
  }

  Widget _buildHeader(MobileItemDetail item, ColorScheme scheme) {
    final meta = categoryMetaOf(item.kind);
    return Row(
      children: [
        ItemBrandBadge(
          kind: item.kind,
          title: item.title,
          urls: item.urls,
          showWebsiteIcons: widget.showWebsiteIcons,
          size: 48,
          borderRadius: 13,
        ),
        const SizedBox(width: 14),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                item.title,
                style: Theme.of(context).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700),
              ),
              Text(
                '${meta.label} · ${_vaultNameFor(item.vaultId)}',
                style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildFooterMeta(MobileItemDetail item, ColorScheme scheme) {
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 6),
      child: Column(
        children: [
          ItemHistory(key: ValueKey(item.id), historyJson: item.historyJson, usageJson: _usageJson),
          const SizedBox(height: 4),
          Text(
            'Coffre : ${_vaultNameFor(item.vaultId)}',
            textAlign: TextAlign.center,
            style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant.withValues(alpha: 0.8)),
          ),
        ],
      ),
    );
  }

  Widget _buildTrashActions(MobileItemDetail item) {
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(12),
        child: Row(
          children: [
            Expanded(
              child: FilledButton.icon(
                onPressed: () async {
                  await restoreItem(itemId: item.id);
                  if (mounted) Navigator.of(context).pop(true);
                },
                icon: const Icon(Icons.restore_rounded),
                label: const Text('Restaurer'),
              ),
            ),
            const SizedBox(width: 10),
            Expanded(
              child: OutlinedButton.icon(
                onPressed: () async {
                  await purgeItem(itemId: item.id);
                  if (mounted) Navigator.of(context).pop(true);
                },
                icon: const Icon(Icons.delete_forever_outlined, color: Colors.red),
                label: const Text('Supprimer', style: TextStyle(color: Colors.red)),
              ),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildTotpCard(ColorScheme scheme) {
    final progress = _totpPeriod > 0 ? (_totpSeconds / _totpPeriod).clamp(0.0, 1.0) : 0.0;
    final copied = _copiedFieldKey == 'totp';
    return Card(
      color: copied ? const Color(0xFF16A34A).withValues(alpha: 0.10) : null,
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: () => _copy(_totpCode!, 'Code 2FA', fieldKey: 'totp'),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Text('Code à usage unique (2FA)', style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant)),
                        if (copied) ...[
                          const SizedBox(width: 8),
                          const _CopiedChip(),
                        ],
                      ],
                    ),
                    const SizedBox(height: 4),
                    Text(
                      _formatTotp(_totpCode!),
                      style: TextStyle(
                        fontSize: 24,
                        fontWeight: FontWeight.w700,
                        letterSpacing: 1.5,
                        color: scheme.primary,
                      ),
                    ),
                  ],
                ),
              ),
              if (_item != null && !_item!.deleted)
                IconButton(
                  tooltip: 'Déplacer vers une autre fiche',
                  icon: Icon(Icons.drive_file_move_outlined, size: 20, color: scheme.onSurfaceVariant),
                  onPressed: () => _showMoveTotpSheet(_item!),
                ),
              SizedBox(
                width: 38,
                height: 38,
                child: Stack(
                  alignment: Alignment.center,
                  children: [
                    CircularProgressIndicator(value: progress, strokeWidth: 3),
                    Text('$_totpSeconds', style: const TextStyle(fontSize: 12, fontWeight: FontWeight.w600)),
                  ],
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  static const List<String> _frenchMonths = [
    'janvier',
    'février',
    'mars',
    'avril',
    'mai',
    'juin',
    'juillet',
    'août',
    'septembre',
    'octobre',
    'novembre',
    'décembre',
  ];

  String _formatPasskeyCreated(BigInt? createdAtUnix) {
    if (createdAtUnix == null || createdAtUnix <= BigInt.zero) {
      return "Clé d'accès enregistrée";
    }
    final raw = createdAtUnix.toInt();
    final ms = raw > 100000000000 ? raw : raw * 1000;
    final dt = DateTime.fromMillisecondsSinceEpoch(ms, isUtc: false);
    final monthName = _frenchMonths[(dt.month - 1).clamp(0, 11)];
    return 'créé le ${dt.day} $monthName ${dt.year}';
  }

  Widget _buildPasskeyRow(MobileItemDetail item, MobilePasskey pk) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final accent = isDark ? const Color(0xFFB4A5FF) : const Color(0xFF6852D6);
    final glyphColor = isDark ? const Color(0xFFB4A5FF) : const Color(0xFF5B46C4);
    final gradStart = isDark
        ? const Color(0xFF8B5CF6).withValues(alpha: 0.10)
        : const Color(0xFF6852D6).withValues(alpha: 0.04);
    final gradEnd = isDark
        ? const Color(0xFF8B5CF6).withValues(alpha: 0.24)
        : const Color(0xFF6852D6).withValues(alpha: 0.14);
    final subColor = Theme.of(context).colorScheme.onSurfaceVariant;

    return Container(
      decoration: BoxDecoration(
        gradient: LinearGradient(
          colors: [gradStart, gradEnd],
          begin: Alignment.centerLeft,
          end: Alignment.centerRight,
        ),
      ),
      padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 12),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'passkey',
                  style: TextStyle(
                    fontSize: 12,
                    fontWeight: FontWeight.w600,
                    color: accent,
                  ),
                ),
                const SizedBox(height: 3),
                Text(
                  _formatPasskeyCreated(pk.createdAtUnix),
                  style: TextStyle(
                    fontSize: 14,
                    color: subColor,
                  ),
                ),
              ],
            ),
          ),
          if (!item.deleted && !item.archived && pk.credentialId.isNotEmpty)
            IconButton(
              icon: Icon(Icons.delete_outline_rounded, size: 18, color: subColor),
              tooltip: 'Supprimer cette passkey',
              visualDensity: VisualDensity.compact,
              onPressed: () async {
                final ok = await showDialog<bool>(
                  context: context,
                  builder: (ctx) => AlertDialog(
                    title: const Text('Supprimer cette passkey ?'),
                    content: Text(
                      "La clé d'accès${pk.rpId.isNotEmpty ? ' pour ${pk.rpId}' : ''} sera retirée de cette fiche.",
                    ),
                    actions: [
                      TextButton(
                        onPressed: () => Navigator.of(ctx).pop(false),
                        child: const Text('Annuler'),
                      ),
                      FilledButton(
                        onPressed: () => Navigator.of(ctx).pop(true),
                        child: const Text('Supprimer'),
                      ),
                    ],
                  ),
                );
                if (ok == true) {
                  await removePasskey(itemId: item.id, credentialId: pk.credentialId);
                  await _load();
                }
              },
            ),
          SizedBox(
            width: 24,
            height: 24,
            child: CustomPaint(
              painter: _PasskeyGlyphPainter(glyphColor),
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildSsoRow(String provider) {
    final meta = ssoProviderMetaOf(provider)!;
    final scheme = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      child: Row(
        children: [
          Container(
            width: 32,
            height: 32,
            decoration: BoxDecoration(
              color: meta.color.withValues(alpha: 0.14),
              borderRadius: BorderRadius.circular(9),
            ),
            child: Icon(meta.icon, color: meta.color, size: 19),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  'Se connecter avec',
                  style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant),
                ),
                const SizedBox(height: 1),
                Text(
                  meta.label,
                  style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildPrimaryFieldsCard(MobileItemDetail item) {
    final bank = isBankAccount(item.kind, item.customFields.map((field) => field.name));
    final userLabel = bank ? bankCustomerIdLabel : 'Identifiant';
    final passwordLabel = bank ? bankAccessCodeLabel : 'Mot de passe';
    final rows = <Widget>[];
    String? ssoProvider;
    String? autofillRule;
    for (final f in item.customFields) {
      if (f.kind == 'sso_provider' && f.value.trim().isNotEmpty) {
        ssoProvider = f.value.trim();
      } else if (f.kind == 'autofill_rule' && f.value.trim().isNotEmpty) {
        autofillRule = f.value.trim().toLowerCase();
      } else if (f.kind == 'strict_host_match' &&
          (f.value.trim().toLowerCase() == 'true' || f.value.trim() == '1')) {
        autofillRule ??= 'exact';
      }
    }

    void appendFields(ItemFieldSlot slot) {
      for (var index = 0; index < item.customFields.length; index++) {
        final field = item.customFields[index];
        if (itemFieldSlot(field.kind, field.name, field.section) == slot && field.value.trim().isNotEmpty) {
          rows.add(_customFieldRow(index, field));
        }
      }
    }

    appendFields(ItemFieldSlot.email);
    if (item.username.trim().isNotEmpty) {
      rows.add(
        _detailRow(
          userLabel,
          item.username,
          fieldKey: 'username',
          onLargeType: () => _showLargeType(userLabel, item.username),
        ),
      );
    }
    if (item.password.isNotEmpty) {
      final strength = evaluatePasswordStrength(item.password);
      rows.add(
        _detailRow(
          passwordLabel,
          item.password,
          fieldKey: 'password',
          secret: true,
          revealed: _revealPassword,
          strengthInfo: bank ? null : strength,
          onToggleReveal: () {
                        setState(() => _revealPassword = !_revealPassword);
                        if (_revealPassword) unawaited(_recordUsage(_item));
                      },
          onLargeType: () => _showLargeType(passwordLabel, item.password),
        ),
      );
    }
    for (var i = 0; i < item.urls.length; i++) {
      final url = item.urls[i];
      if (url.trim().isEmpty) continue;
      final badge = i == 0 && autofillRule == 'exact'
          ? 'Hôte exact'
          : (i == 0 && autofillRule == 'never' ? 'Jamais remplir' : null);
      rows.add(
        _detailRow(
          itemWebsiteLabel,
          url,
          fieldKey: 'url:$i',
          trailingBadge: badge,
        ),
      );
    }
    appendFields(ItemFieldSlot.website);
    for (final (index, field) in item.customFields.indexed) {
      if (field.section.trim().isEmpty && _isCustomRow(field)) {
        rows.add(_customFieldRow(index, field));
      }
    }
    for (final pk in item.passkeys) {
      rows.add(_buildPasskeyRow(item, pk));
    }
    if (ssoProvider != null) {
      rows.add(_buildSsoRow(ssoProvider));
    }
    if (rows.isEmpty) return const SizedBox.shrink();
    return Card(
      clipBehavior: Clip.antiAlias,
      child: Column(
        children: [
          for (var i = 0; i < rows.length; i++) ...[
            if (i > 0) const Divider(height: 1),
            rows[i],
          ],
        ],
      ),
    );
  }

  Future<void> _toggleRecoveryCodeUsed(
    MobileItemDetail item,
    int fieldIndex,
    List<RecoveryCodeEntry> entries,
    int codeIndex,
  ) async {
    final updatedEntries = <RecoveryCodeEntry>[
      for (var i = 0; i < entries.length; i++)
        i == codeIndex ? entries[i].copyWith(used: !entries[i].used) : entries[i],
    ];
    final nextFields = <MobileCustomField>[
      for (var i = 0; i < item.customFields.length; i++)
        i == fieldIndex
            ? MobileCustomField(
                name: item.customFields[i].name,
                value: serializeRecoveryCodes(updatedEntries),
                kind: item.customFields[i].kind,
                section: item.customFields[i].section,
              )
            : item.customFields[i],
    ];
    final draft = MobileItemDraft(
      id: item.id,
      kind: item.kind,
      title: item.title,
      urls: item.urls,
      username: item.username,
      password: item.password,
      totpUri: item.totpUri,
      notes: item.notes,
      customFields: nextFields,
      tags: item.tags,
      favorite: item.favorite,
    );
    await saveItem(vaultId: item.vaultId, draft: draft);
    await _load();
  }

  List<Widget> _buildRecoveryCodesSections(MobileItemDetail item, ColorScheme scheme) {
    final widgets = <Widget>[];
    for (var idx = 0; idx < item.customFields.length; idx++) {
      final field = item.customFields[idx];
      if (field.kind != 'recovery_codes') continue;
      final entries = parseRecoveryCodes(field.value);
      if (entries.isEmpty) continue;
      final available = entries.where((e) => !e.used).length;

      widgets.add(const SizedBox(height: 14));
      widgets.add(
        Card(
          child: Padding(
            padding: const EdgeInsets.all(14),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        '${field.name.isNotEmpty ? field.name : "Codes de secours 2FA"} · $available/${entries.length}',
                        style: TextStyle(
                          fontSize: 13,
                          fontWeight: FontWeight.w600,
                          color: scheme.onSurfaceVariant,
                        ),
                      ),
                    ),
                    TextButton(
                      onPressed: () {
                        setState(() => _revealRecoveryCodes = !_revealRecoveryCodes);
                        if (_revealRecoveryCodes) unawaited(_recordUsage(_item));
                      },
                      child: Text(_revealRecoveryCodes ? 'Masquer' : 'Afficher'),
                    ),
                    IconButton(
                      icon: const Icon(Icons.copy_all_rounded, size: 20),
                      tooltip: 'Copier les codes',
                      onPressed: () {
                        final active = entries.where((e) => !e.used).map((e) => e.code).toList();
                        final text = (active.isNotEmpty ? active : entries.map((e) => e.code)).join('\n');
                        _copy(text, 'Codes de secours');
                      },
                    ),
                  ],
                ),
                const SizedBox(height: 8),
                GridView.builder(
                  shrinkWrap: true,
                  physics: const NeverScrollableScrollPhysics(),
                  gridDelegate: const SliverGridDelegateWithFixedCrossAxisCount(
                    crossAxisCount: 2,
                    mainAxisSpacing: 8,
                    crossAxisSpacing: 8,
                    childAspectRatio: 3.1,
                  ),
                  itemCount: entries.length,
                  itemBuilder: (_, i) {
                    final entry = entries[i];
                    final display = _revealRecoveryCodes
                        ? entry.code
                        : (entry.code.length >= 4
                            ? '${entry.code.substring(0, 2)}••••${entry.code.substring(entry.code.length - 2)}'
                            : '••••••');
                    return Container(
                      decoration: BoxDecoration(
                        color: entry.used
                            ? scheme.error.withValues(alpha: 0.06)
                            : scheme.surfaceContainerHighest.withValues(alpha: 0.55),
                        borderRadius: BorderRadius.circular(10),
                        border: Border.all(
                          color: entry.used
                              ? scheme.error.withValues(alpha: 0.32)
                              : scheme.outlineVariant,
                        ),
                      ),
                      child: Row(
                        children: [
                          Expanded(
                            child: InkWell(
                              borderRadius: const BorderRadius.horizontal(left: Radius.circular(10)),
                              onTap: () => _copy(entry.code, 'Code de secours'),
                              child: Center(
                                child: Padding(
                                  padding: const EdgeInsets.symmetric(horizontal: 6),
                                  child: Opacity(
                                    opacity: entry.used ? 0.52 : 1.0,
                                    child: Text(
                                      display,
                                      maxLines: 1,
                                      overflow: TextOverflow.ellipsis,
                                      style: TextStyle(
                                        fontFamily: 'Menlo',
                                        fontSize: 12.5,
                                        fontWeight: FontWeight.w600,
                                        decoration: entry.used ? TextDecoration.lineThrough : null,
                                      ),
                                    ),
                                  ),
                                ),
                              ),
                            ),
                          ),
                          Container(
                            decoration: BoxDecoration(
                              color: entry.used ? scheme.error.withValues(alpha: 0.12) : Colors.transparent,
                              borderRadius: const BorderRadius.horizontal(right: Radius.circular(9)),
                              border: Border(
                                left: BorderSide(
                                  color: entry.used
                                      ? scheme.error.withValues(alpha: 0.25)
                                      : scheme.outlineVariant,
                                ),
                              ),
                            ),
                            child: InkWell(
                              borderRadius: const BorderRadius.horizontal(right: Radius.circular(9)),
                              onTap: () => _toggleRecoveryCodeUsed(item, idx, entries, i),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                                child: Icon(
                                  entry.used ? Icons.close_rounded : Icons.check_rounded,
                                  size: 16,
                                  color: entry.used ? scheme.error : scheme.onSurfaceVariant,
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    );
                  },
                ),
              ],
            ),
          ),
        ),
      );
    }
    return widgets;
  }

  Widget _customFieldRow(int idx, MobileCustomField field) {
    final isSec = field.kind == 'password' || field.kind == 'security' || field.kind == 'concealed';
    final isCard = _isCardNumber(field);
    final revealed = _revealedFields.contains(idx);
    final label = field.name.isNotEmpty ? field.name : switch (field.kind) {
      'email' => itemEmailLabel,
      'url' => itemWebsiteLabel,
      _ => 'Champ',
    };
    return _detailRow(
      label,
      field.value,
      fieldKey: _customKeys[idx],
      secret: isSec || isCard,
      maskedOverride: isCard && !revealed ? _maskCard(field.value) : null,
      revealed: revealed,
      onToggleReveal: () => setState(() {
        if (revealed) {
          _revealedFields.remove(idx);
        } else {
          _revealedFields.add(idx);
          unawaited(_recordUsage(_item));
        }
      }),
      onLargeType: () => _showLargeType(label, field.value),
    );
  }

  bool _isCustomRow(MobileCustomField field) =>
      !const {'recovery_codes', 'sso_provider', 'autofill_rule', 'strict_host_match'}.contains(field.kind) &&
      itemFieldSlot(field.kind, field.name, field.section) == ItemFieldSlot.other &&
      (field.name.isNotEmpty || field.value.isNotEmpty);

  List<Widget> _buildCustomFieldSections(MobileItemDetail item) {
    final grouped = <String, List<MapEntry<int, MobileCustomField>>>{};
    for (var i = 0; i < item.customFields.length; i++) {
      final f = item.customFields[i];
      if (!_isCustomRow(f)) continue;
      final sec = f.section.trim();
      if (sec.isEmpty) continue;
      grouped.putIfAbsent(sec, () => []).add(MapEntry(i, f));
    }

    final widgets = <Widget>[];
    for (final entry in grouped.entries) {
      widgets.add(const SizedBox(height: 14));
      if (entry.key.isNotEmpty) {
        widgets.add(
          Padding(
            padding: const EdgeInsets.only(left: 4, bottom: 6),
            child: Text(
              entry.key,
              style: TextStyle(
                fontSize: 12.5,
                fontWeight: FontWeight.w600,
                color: Theme.of(context).colorScheme.onSurfaceVariant,
              ),
            ),
          ),
        );
      }
      widgets.add(
        Card(
          clipBehavior: Clip.antiAlias,
          child: Column(
            children: [
              for (var j = 0; j < entry.value.length; j++) ...[
                if (j > 0) const Divider(height: 1),
                _customFieldRow(entry.value[j].key, entry.value[j].value),
              ],
            ],
          ),
        ),
      );
    }
    return widgets;
  }

  Widget _buildWifiQrCard(MobileItemDetail item) {
    String ssid = item.title;
    final String password = wifiPasswordOf(item.customFields) ?? item.password;
    String security = 'WPA';
    for (final f in item.customFields) {
      if (RegExp(r'ssid|r[eé]seau', caseSensitive: false).hasMatch(f.name) && f.value.isNotEmpty) {
        ssid = f.value;
      } else if (RegExp(r's[eé]curit', caseSensitive: false).hasMatch(f.name) && f.value.isNotEmpty) {
        security = f.value;
      }
    }
    final payload = buildWifiQrPayload(ssid, password, security);
    return Card(
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          children: [
            Text('Code QR Wi-Fi · $ssid', style: const TextStyle(fontWeight: FontWeight.w600)),
            const SizedBox(height: 12),
            Container(
              padding: const EdgeInsets.all(10),
              decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(12)),
              child: QrImageView(data: payload, version: QrVersions.auto, size: 170),
            ),
          ],
        ),
      ),
    );
  }

  Widget _detailRow(
    String label,
    String value, {
    required String fieldKey,
    bool secret = false,
    String? maskedOverride,
    bool revealed = false,
    PasswordStrengthInfo? strengthInfo,
    String? trailingBadge,
    VoidCallback? onToggleReveal,
    VoidCallback? onLargeType,
  }) {
    final scheme = Theme.of(context).colorScheme;
    final display = !secret || revealed ? value : (maskedOverride ?? '••••••••••••');
    final isCopied = _copiedFieldKey == fieldKey;
    final isPinned = _pinnedFieldKeys.contains(fieldKey);

    return AnimatedContainer(
      duration: const Duration(milliseconds: 180),
      color: isCopied ? const Color(0xFF16A34A).withValues(alpha: 0.11) : Colors.transparent,
      child: InkWell(
        onTap: () => _copy(value, label, fieldKey: fieldKey),
        child: Padding(
          padding: const EdgeInsets.fromLTRB(14, 11, 6, 11),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Text(
                          label,
                          style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant),
                        ),
                        if (isPinned) ...[
                          const SizedBox(width: 6),
                          Icon(Icons.push_pin_rounded, size: 12, color: scheme.primary),
                        ],
                        if (trailingBadge != null) ...[
                          const SizedBox(width: 6),
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
                            decoration: BoxDecoration(
                              color: scheme.surfaceContainerHighest,
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: Text(
                              trailingBadge,
                              style: TextStyle(
                                fontSize: 10.5,
                                fontWeight: FontWeight.w600,
                                color: scheme.onSurfaceVariant,
                              ),
                            ),
                          ),
                        ],
                        if (strengthInfo != null && strengthInfo.score > 0) ...[
                          const SizedBox(width: 8),
                          Container(
                            padding: const EdgeInsets.symmetric(horizontal: 6, vertical: 1),
                            decoration: BoxDecoration(
                              color: strengthInfo.color.withValues(alpha: 0.14),
                              borderRadius: BorderRadius.circular(999),
                            ),
                            child: Text(
                              strengthInfo.label,
                              style: TextStyle(
                                fontSize: 10.5,
                                fontWeight: FontWeight.w700,
                                color: strengthInfo.color,
                              ),
                            ),
                          ),
                        ],
                        if (isCopied) ...[
                          const SizedBox(width: 8),
                          const _CopiedChip(),
                        ],
                      ],
                    ),
                    const SizedBox(height: 2),
                    Text(
                      display,
                      style: TextStyle(
                        fontSize: 15,
                        fontFamily: secret && revealed ? 'monospace' : null,
                      ),
                    ),
                  ],
                ),
              ),
              if (secret && onToggleReveal != null)
                IconButton(
                  icon: Icon(revealed ? Icons.visibility_off_outlined : Icons.visibility_outlined, size: 20),
                  tooltip: revealed ? 'Masquer' : 'Afficher',
                  onPressed: onToggleReveal,
                ),
              PopupMenuButton<String>(
                tooltip: 'Actions du champ',
                icon: Icon(Icons.more_horiz_rounded, size: 20, color: scheme.onSurfaceVariant),
                onSelected: (action) async {
                  if (action == 'copy') {
                    await _copy(value, label, fieldKey: fieldKey);
                  } else if (action == 'reveal') {
                    onToggleReveal?.call();
                  } else if (action == 'large') {
                    onLargeType?.call();
                  } else if (action == 'pin') {
                    await _togglePinField(
                      fieldKey: fieldKey,
                      fieldLabel: label,
                      secret: secret,
                    );
                  }
                },
                itemBuilder: (_) => [
                  const PopupMenuItem(
                    value: 'copy',
                    child: ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(Icons.copy_rounded, size: 19),
                      title: Text('Copier'),
                    ),
                  ),
                  if (secret && onToggleReveal != null)
                    PopupMenuItem(
                      value: 'reveal',
                      child: ListTile(
                        dense: true,
                        contentPadding: EdgeInsets.zero,
                        leading: Icon(
                          revealed ? Icons.visibility_off_outlined : Icons.visibility_outlined,
                          size: 19,
                        ),
                        title: Text(revealed ? 'Masquer' : 'Révéler'),
                      ),
                    ),
                  if (onLargeType != null)
                    const PopupMenuItem(
                      value: 'large',
                      child: ListTile(
                        dense: true,
                        contentPadding: EdgeInsets.zero,
                        leading: Icon(Icons.text_fields_rounded, size: 19),
                        title: Text('Afficher en gros caractères'),
                      ),
                    ),
                  PopupMenuItem(
                    value: 'pin',
                    child: ListTile(
                      dense: true,
                      contentPadding: EdgeInsets.zero,
                      leading: Icon(
                        isPinned ? Icons.push_pin_outlined : Icons.push_pin_rounded,
                        size: 19,
                      ),
                      title: Text(isPinned ? 'Désépingler de l\'Accueil' : 'Épingler à l\'Accueil'),
                    ),
                  ),
                ],
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _CopiedChip extends StatelessWidget {
  const _CopiedChip();

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 7, vertical: 1.5),
      decoration: BoxDecoration(
        color: const Color(0xFF16A34A),
        borderRadius: BorderRadius.circular(999),
      ),
      child: const Text(
        'Copié',
        style: TextStyle(
          color: Colors.white,
          fontSize: 10.5,
          fontWeight: FontWeight.w700,
        ),
      ),
    );
  }
}

class _LargeCharCell extends StatelessWidget {
  final String char;
  final int index;

  const _LargeCharCell({required this.char, required this.index});

  @override
  Widget build(BuildContext context) {
    final color = RegExp(r'[0-9]').hasMatch(char)
        ? const Color(0xFF60A5FA)
        : RegExp(r'[a-zA-Z]').hasMatch(char)
            ? Colors.white
            : const Color(0xFFFBBF24);
    return Container(
      width: 44,
      padding: const EdgeInsets.symmetric(vertical: 8),
      decoration: BoxDecoration(
        color: Colors.white.withValues(alpha: 0.08),
        borderRadius: BorderRadius.circular(10),
      ),
      child: Column(
        children: [
          Text(
            char == ' ' ? '␣' : char,
            style: TextStyle(color: color, fontSize: 24, fontWeight: FontWeight.w700, fontFamily: 'monospace'),
          ),
          const SizedBox(height: 2),
          Text('$index', style: const TextStyle(color: Colors.white38, fontSize: 10)),
        ],
      ),
    );
  }
}

class _PasskeyGlyphPainter extends CustomPainter {
  final Color color;

  const _PasskeyGlyphPainter(this.color);

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = color
      ..style = PaintingStyle.fill;
    final sx = size.width / 24.0;
    final sy = size.height / 24.0;

    // Person head
    canvas.drawCircle(Offset(9.0 * sx, 7.5 * sy), 3.6 * sx, paint);

    // Person shoulders
    final body = Path()
      ..moveTo(2.75 * sx, 18.8 * sy)
      ..cubicTo(2.75 * sx, 15.2 * sy, 5.5 * sx, 13.25 * sy, 9.0 * sx, 13.25 * sy)
      ..cubicTo(11.3 * sx, 13.25 * sy, 13.1 * sx, 14.1 * sy, 13.8 * sx, 15.6 * sy)
      ..lineTo(12.2 * sx, 18.8 * sy)
      ..close();
    canvas.drawPath(body, paint);

    // Key ring + blade
    final keyStroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 2.0 * sx
      ..strokeCap = StrokeCap.round
      ..strokeJoin = StrokeJoin.round;
    canvas.drawCircle(Offset(17.1 * sx, 14.3 * sy), 2.5 * sx, keyStroke);
    canvas.drawLine(Offset(19.0 * sx, 16.2 * sy), Offset(21.6 * sx, 18.8 * sy), keyStroke);
    canvas.drawLine(Offset(20.5 * sx, 17.7 * sy), Offset(19.6 * sx, 18.6 * sy), keyStroke);
  }

  @override
  bool shouldRepaint(covariant _PasskeyGlyphPainter oldDelegate) => oldDelegate.color != color;
}

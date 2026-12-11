import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/utils/recovery_codes.dart';
import 'package:mobile/widgets/brand_badge.dart';
import 'package:mobile/widgets/watchtower_sheet.dart';
import 'package:qr_flutter/qr_flutter.dart';

class ItemDetailScreen extends StatefulWidget {
  final String itemId;
  final List<MobileVault> vaults;
  final bool showWebsiteIcons;

  const ItemDetailScreen({
    super.key,
    required this.itemId,
    required this.vaults,
    this.showWebsiteIcons = true,
  });

  @override
  State<ItemDetailScreen> createState() => _ItemDetailScreenState();
}

class _ItemDetailScreenState extends State<ItemDetailScreen> {
  MobileItemDetail? _item;
  List<MobileSecurityAlert> _itemAlerts = [];
  bool _loading = true;
  String? _error;
  bool _revealPassword = false;
  bool _revealRecoveryCodes = false;
  final Set<int> _revealedFields = <int>{};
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
    super.dispose();
  }

  Future<void> _load() async {
    setState(() {
      _loading = true;
      _error = null;
    });
    try {
      final detail = await getItem(itemId: widget.itemId);
      List<MobileSecurityAlert> alerts = [];
      if (!detail.deleted && !detail.archived) {
        try {
          final audit = await securityAudit();
          alerts = audit.alerts.where((a) => a.itemId == detail.id).toList();
        } catch (_) {}
      }
      if (!mounted) return;
      setState(() {
        _item = detail;
        _itemAlerts = alerts;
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

  Future<void> _copy(String value, String label) async {
    await Clipboard.setData(ClipboardData(text: value));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(
        content: Text('$label copié'),
        duration: const Duration(seconds: 2),
        behavior: SnackBarBehavior.floating,
      ),
    );
  }

  void _showLargeType(String label, String text) {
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

  Future<void> _openEdit() async {
    final item = _item;
    if (item == null) return;
    final saved = await Navigator.of(context).push<bool>(
      MaterialPageRoute(
        builder: (_) => ItemEditorScreen(
          vaults: widget.vaults,
          initialVaultId: item.vaultId,
          existing: item,
        ),
      ),
    );
    if (saved == true) {
      await _load();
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
                if (action == 'archive') {
                  await archiveItem(itemId: item.id, archived: !item.archived);
                  if (context.mounted) Navigator.of(context).pop(true);
                } else if (action == 'delete') {
                  await deleteItem(itemId: item.id);
                  if (context.mounted) Navigator.of(context).pop(true);
                }
              },
              itemBuilder: (_) => [
                PopupMenuItem(
                  value: 'archive',
                  child: Text(item.archived ? 'Désarchiver' : 'Archiver'),
                ),
                const PopupMenuItem(
                  value: 'delete',
                  child: Text('Mettre à la corbeille', style: TextStyle(color: Colors.red)),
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
                  padding: const EdgeInsets.fromLTRB(16, 8, 16, 32),
                  children: [
                    _buildHeader(item, scheme),
                    if (!item.deleted && !item.archived && _itemAlerts.isNotEmpty) ...[
                      const SizedBox(height: 12),
                      ItemSecurityBanner(
                        alerts: _itemAlerts,
                        onEditItem: _openEdit,
                        onDismiss: (alertKey) async {
                          final messenger = ScaffoldMessenger.of(context);
                          await dismissSecurityAlert(alertKey: alertKey);
                          if (!mounted) return;
                          messenger.showSnackBar(
                            const SnackBar(
                              content: Text('Rappel ignoré pour cet élément.'),
                              behavior: SnackBarBehavior.floating,
                            ),
                          );
                          await _load();
                        },
                        onFeedback: (msg) {
                          if (!mounted) return;
                          ScaffoldMessenger.of(context).showSnackBar(
                            SnackBar(
                              content: Text(msg),
                              behavior: SnackBarBehavior.floating,
                            ),
                          );
                        },
                      ),
                    ],
                    if (item.deleted) ...[
                      const SizedBox(height: 12),
                      _buildTrashActions(item),
                    ],
                    if (_totpCode != null && _totpCode!.isNotEmpty) ...[
                      const SizedBox(height: 14),
                      _buildTotpCard(scheme),
                    ],
                    const SizedBox(height: 14),
                    _buildPrimaryFieldsCard(item),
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
                meta.label,
                style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13),
              ),
            ],
          ),
        ),
      ],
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
    return Card(
      child: InkWell(
        borderRadius: BorderRadius.circular(14),
        onTap: () => _copy(_totpCode!, 'Code 2FA'),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 14),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('Code à usage unique (2FA)', style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant)),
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

  Widget _buildPrimaryFieldsCard(MobileItemDetail item) {
    final rows = <Widget>[];
    if (item.username.isNotEmpty) {
      rows.add(_detailRow('Identifiant', item.username));
    }
    for (final pk in item.passkeys) {
      rows.add(_buildPasskeyRow(item, pk));
    }
    if (item.password.isNotEmpty) {
      rows.add(
        _detailRow(
          'Mot de passe',
          item.password,
          secret: true,
          revealed: _revealPassword,
          onToggleReveal: () => setState(() => _revealPassword = !_revealPassword),
          onLargeType: () => _showLargeType('Mot de passe', item.password),
        ),
      );
    }
    for (final url in item.urls) {
      rows.add(_detailRow('Site web', url));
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
                      onPressed: () => setState(() => _revealRecoveryCodes = !_revealRecoveryCodes),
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
                    return Opacity(
                      opacity: entry.used ? 0.45 : 1.0,
                      child: Container(
                        decoration: BoxDecoration(
                          color: scheme.surfaceContainerHighest.withValues(alpha: 0.55),
                          borderRadius: BorderRadius.circular(10),
                          border: Border.all(color: scheme.outlineVariant),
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
                            InkWell(
                              borderRadius: const BorderRadius.horizontal(right: Radius.circular(10)),
                              onTap: () => _toggleRecoveryCodeUsed(item, idx, entries, i),
                              child: Padding(
                                padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                                child: Icon(
                                  entry.used ? Icons.replay_rounded : Icons.check_rounded,
                                  size: 16,
                                  color: entry.used ? scheme.onSurfaceVariant : scheme.primary,
                                ),
                              ),
                            ),
                          ],
                        ),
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

  List<Widget> _buildCustomFieldSections(MobileItemDetail item) {
    final grouped = <String, List<MapEntry<int, MobileCustomField>>>{};
    for (var i = 0; i < item.customFields.length; i++) {
      final f = item.customFields[i];
      if (f.kind == 'recovery_codes') continue;
      if (f.name.isEmpty && f.value.isEmpty) continue;
      final sec = f.section.trim();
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
          child: Column(
            children: [
              for (var j = 0; j < entry.value.length; j++) ...[
                if (j > 0) const Divider(height: 1),
                Builder(
                  builder: (_) {
                    final idx = entry.value[j].key;
                    final field = entry.value[j].value;
                    final isSec = field.kind == 'password' || field.kind == 'security';
                    final isCard = _isCardNumber(field);
                    final revealed = _revealedFields.contains(idx);
                    return _detailRow(
                      field.name.isEmpty ? 'Champ' : field.name,
                      field.value,
                      secret: isSec || isCard,
                      maskedOverride: isCard && !revealed ? _maskCard(field.value) : null,
                      revealed: revealed,
                      onToggleReveal: () => setState(() {
                        if (revealed) {
                          _revealedFields.remove(idx);
                        } else {
                          _revealedFields.add(idx);
                        }
                      }),
                      onLargeType: isSec ? () => _showLargeType(field.name, field.value) : null,
                    );
                  },
                ),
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
    String password = item.password;
    String security = 'WPA';
    for (final f in item.customFields) {
      if (RegExp(r'ssid|r[eé]seau', caseSensitive: false).hasMatch(f.name) && f.value.isNotEmpty) {
        ssid = f.value;
      } else if (f.kind == 'password' && !RegExp(r'admin', caseSensitive: false).hasMatch(f.name) && f.value.isNotEmpty) {
        password = f.value;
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
    bool secret = false,
    String? maskedOverride,
    bool revealed = false,
    VoidCallback? onToggleReveal,
    VoidCallback? onLargeType,
  }) {
    final display = !secret || revealed ? value : (maskedOverride ?? '••••••••••••');
    return InkWell(
      onTap: () => _copy(value, label),
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 11),
        child: Row(
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(label, style: TextStyle(fontSize: 11.5, color: Theme.of(context).colorScheme.onSurfaceVariant)),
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
                onPressed: onToggleReveal,
              ),
            if (onLargeType != null)
              IconButton(
                icon: const Icon(Icons.text_fields_rounded, size: 20),
                tooltip: 'Gros caractères',
                onPressed: onLargeType,
              ),
            IconButton(
              icon: const Icon(Icons.copy_rounded, size: 19),
              onPressed: () => _copy(value, label),
            ),
          ],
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

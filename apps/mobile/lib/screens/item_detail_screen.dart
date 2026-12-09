import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/screens/item_editor_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:qr_flutter/qr_flutter.dart';

class ItemDetailScreen extends StatefulWidget {
  final String itemId;
  final List<MobileVault> vaults;

  const ItemDetailScreen({
    super.key,
    required this.itemId,
    required this.vaults,
  });

  @override
  State<ItemDetailScreen> createState() => _ItemDetailScreenState();
}

class _ItemDetailScreenState extends State<ItemDetailScreen> {
  MobileItemDetail? _item;
  bool _loading = true;
  String? _error;
  bool _revealPassword = false;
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
      if (!mounted) return;
      setState(() {
        _item = detail;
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
        Container(
          width: 48,
          height: 48,
          decoration: BoxDecoration(
            color: meta.color.withValues(alpha: 0.15),
            borderRadius: BorderRadius.circular(13),
          ),
          child: Icon(meta.icon, color: meta.color, size: 26),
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

  Widget _buildPrimaryFieldsCard(MobileItemDetail item) {
    final rows = <Widget>[];
    if (item.username.isNotEmpty) {
      rows.add(_detailRow('Identifiant', item.username));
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

  List<Widget> _buildCustomFieldSections(MobileItemDetail item) {
    final grouped = <String, List<MapEntry<int, MobileCustomField>>>{};
    for (var i = 0; i < item.customFields.length; i++) {
      final f = item.customFields[i];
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

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/brand_badge.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

class GoogleAuthImportScreen extends StatefulWidget {
  final String defaultVaultId;
  final bool showWebsiteIcons;

  const GoogleAuthImportScreen({
    super.key,
    required this.defaultVaultId,
    this.showWebsiteIcons = true,
  });

  @override
  State<GoogleAuthImportScreen> createState() => _GoogleAuthImportScreenState();
}

class _EditableImportRow {
  final String issuer;
  final String account;
  final String totpUri;
  final bool isHotp;
  String action; // "attach" | "replace" | "create" | "skip"
  String? targetItemId;
  String? targetItemTitle;
  String? targetItemUsername;
  final String originalReason;

  _EditableImportRow({
    required this.issuer,
    required this.account,
    required this.totpUri,
    required this.isHotp,
    required this.action,
    required this.targetItemId,
    required this.targetItemTitle,
    required this.targetItemUsername,
    required this.originalReason,
  });

  String get displayTitle {
    if (issuer.trim().isNotEmpty) return issuer.trim();
    if (account.trim().isNotEmpty) return account.trim();
    return 'Compte 2FA';
  }
}

class _GoogleAuthImportScreenState extends State<GoogleAuthImportScreen> {
  final MobileScannerController _scanner = MobileScannerController(
    formats: const [BarcodeFormat.qrCode],
  );
  bool _torchOn = false;
  bool _busy = false;
  bool _usedScreenshot = false;

  // Collected QR batches before preview
  final List<String> _payloads = [];
  final Set<String> _seenPayloads = {};
  final Map<int, Set<int>> _batchIndexes = {};
  final Map<int, int> _batchSizes = {};
  int? _activeBatchId;
  int _detectedEntriesCount = 0;
  String? _lastScanFeedback;
  DateTime _lastScanAt = DateTime.fromMillisecondsSinceEpoch(0);

  // Preview stage state
  bool _inPreview = false;
  List<_EditableImportRow> _rows = [];
  List<MobileItemSummary> _allItems = [];

  @override
  void dispose() {
    _scanner.dispose();
    super.dispose();
  }

  void _snack(String message) {
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(message), duration: const Duration(seconds: 3)),
    );
  }

  int get _activeBatchExpectedSize {
    final id = _activeBatchId;
    if (id == null) return 0;
    return _batchSizes[id] ?? 0;
  }

  int get _activeBatchScannedCount {
    final id = _activeBatchId;
    if (id == null) return 0;
    return _batchIndexes[id]?.length ?? 0;
  }

  bool get _hasIncompleteMultiBatch {
    final expected = _activeBatchExpectedSize;
    return expected > 1 && _activeBatchScannedCount < expected;
  }

  Future<bool> _ingestRawQr(String raw, {required bool fromImage}) async {
    final trimmed = raw.trim();
    if (trimmed.isEmpty) return false;
    try {
      final batch = await parseGoogleAuthQrBatch(raw: trimmed);
      if (_seenPayloads.contains(trimmed)) {
        if (!fromImage && mounted) {
          setState(() {
            _lastScanFeedback = batch.batchSize > 1
                ? 'QR ${batch.batchIndex + 1}/${batch.batchSize} déjà scanné. Passez au suivant.'
                : 'Ce QR code est déjà ajouté. Scannez le suivant ou touchez Vérifier.';
          });
        }
        return false;
      }

      _seenPayloads.add(trimmed);
      _payloads.add(trimmed);
      if (fromImage) _usedScreenshot = true;
      _detectedEntriesCount += batch.entries.length;
      if (batch.batchSize > 1) {
        _activeBatchId = batch.batchId;
        _batchSizes[batch.batchId] = batch.batchSize;
        (_batchIndexes[batch.batchId] ??= <int>{}).add(batch.batchIndex);
      }

      HapticFeedback.mediumImpact();
      if (!mounted) return true;

      setState(() {
        if (batch.batchSize > 1) {
          final scanned = _batchIndexes[batch.batchId]?.length ?? 1;
          final remaining = batch.batchSize - scanned;
          _lastScanFeedback = remaining > 0
              ? 'QR ${batch.batchIndex + 1}/${batch.batchSize} ajouté (${batch.entries.length} codes, $_detectedEntriesCount au total). Encore $remaining QR.'
              : 'QR ${batch.batchIndex + 1}/${batch.batchSize} ajouté ($_detectedEntriesCount codes au total).';
        } else {
          _lastScanFeedback =
              '${batch.entries.length} code(s) ajouté(s) ($_detectedEntriesCount au total).';
        }
      });

      final batchComplete =
          batch.batchSize <= 1 ||
          (_batchIndexes[batch.batchId]?.length ?? 0) >= batch.batchSize;
      if (batchComplete && !fromImage) {
        await _openPreview();
      }
      return true;
    } catch (err) {
      if (mounted) {
        setState(() => _lastScanFeedback = err.toString());
      }
      return false;
    }
  }

  void _onCameraDetect(BarcodeCapture capture) {
    if (_inPreview || _busy) return;
    final now = DateTime.now();
    if (now.difference(_lastScanAt).inMilliseconds < 900) return;
    for (final barcode in capture.barcodes) {
      final raw = barcode.rawValue?.trim();
      if (raw != null && raw.isNotEmpty) {
        _lastScanAt = now;
        _ingestRawQr(raw, fromImage: false);
        return;
      }
    }
  }

  Future<void> _pickScreenshots() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final picked = await FilePicker.pickFiles(type: FileType.image);
      if (picked.isEmpty || !mounted) return;

      var addedCount = 0;
      var duplicateCount = 0;
      for (final file in picked) {
        final path = file.path;
        if (path == null) continue;
        final capture = await _scanner.analyzeImage(
          path,
          formats: const [BarcodeFormat.qrCode],
        );
        final barcodes = capture?.barcodes ?? const <Barcode>[];
        for (final barcode in barcodes) {
          final raw = barcode.rawValue?.trim();
          if (raw != null && raw.isNotEmpty) {
            final wasSeen = _seenPayloads.contains(raw);
            final ok = await _ingestRawQr(raw, fromImage: true);
            if (ok) {
              addedCount += 1;
            } else if (wasSeen) {
              duplicateCount += 1;
            }
          }
        }
      }

      if (!mounted) return;
      if (addedCount == 0) {
        _snack(
          duplicateCount > 0
              ? 'Ces QR codes ont déjà été ajoutés.'
              : 'Aucun QR code Google Authenticator détecté sur ces images.',
        );
        return;
      }
      if (_payloads.isNotEmpty && !_hasIncompleteMultiBatch) {
        await _loadPreview();
      }
    } catch (err) {
      _snack('Lecture des captures impossible : $err');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _loadPreview() async {
    final results = await previewGoogleAuthImport(qrPayloads: List<String>.from(_payloads));
    final items = await listItems(vaultId: null, section: 'all');
    if (!mounted) return;
    final rows = results.map((m) {
      final initialAction = switch (m.suggestedAction) {
        'attach' => 'attach',
        'create' => 'create',
        _ => 'skip',
      };
      return _EditableImportRow(
        issuer: m.issuer,
        account: m.account,
        totpUri: m.totpUri,
        isHotp: m.isHotp,
        action: initialAction,
        targetItemId: m.matchedItemId,
        targetItemTitle: m.matchedItemTitle,
        targetItemUsername: m.matchedItemUsername,
        originalReason: m.suggestedAction,
      );
    }).toList();

    await _scanner.stop();
    if (!mounted) return;
    setState(() {
      _rows = rows;
      _allItems = items;
      _inPreview = true;
    });
  }

  Future<void> _openPreview() async {
    if (_payloads.isEmpty || _busy) return;
    setState(() => _busy = true);
    try {
      await _loadPreview();
    } catch (err) {
      _snack('Analyse impossible : $err');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _editRowTarget(_EditableImportRow row) async {
    if (row.isHotp) {
      _snack('Ce code utilise un compteur (HOTP), format non pris en charge.');
      return;
    }

    final searchCtrl = TextEditingController();
    var query = '';
    final choice = await showModalBottomSheet<({String action, MobileItemSummary? item})>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setSheetState) {
          final scheme = Theme.of(ctx).colorScheme;
          final q = query.trim().toLowerCase();
          final filtered = _allItems.where((it) {
            if (q.isEmpty) return true;
            final hay = '${it.title} ${it.username} ${it.urls.join(' ')}'.toLowerCase();
            return hay.contains(q);
          }).toList();

          return SafeArea(
            child: DraggableScrollableSheet(
              expand: false,
              initialChildSize: 0.82,
              maxChildSize: 0.94,
              builder: (_, scrollCtrl) => Column(
                children: [
                  Padding(
                    padding: const EdgeInsets.fromLTRB(18, 4, 18, 10),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Text(
                          row.displayTitle,
                          style: const TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                        ),
                        if (row.account.isNotEmpty)
                          Text(
                            row.account,
                            style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                          ),
                        const SizedBox(height: 12),
                        Row(
                          children: [
                            Expanded(
                              child: OutlinedButton.icon(
                                onPressed: () => Navigator.of(ctx).pop((action: 'create', item: null)),
                                icon: const Icon(Icons.add_rounded, size: 18),
                                label: const Text('Créer une fiche'),
                              ),
                            ),
                            const SizedBox(width: 8),
                            Expanded(
                              child: OutlinedButton.icon(
                                onPressed: () => Navigator.of(ctx).pop((action: 'skip', item: null)),
                                icon: const Icon(Icons.block_rounded, size: 18),
                                label: const Text('Ignorer'),
                              ),
                            ),
                          ],
                        ),
                        const SizedBox(height: 10),
                        TextField(
                          controller: searchCtrl,
                          decoration: const InputDecoration(
                            hintText: 'Associer à une fiche existante…',
                            prefixIcon: Icon(Icons.search_rounded),
                            isDense: true,
                          ),
                          onChanged: (v) => setSheetState(() => query = v),
                        ),
                      ],
                    ),
                  ),
                  const Divider(height: 1),
                  Expanded(
                    child: ListView.separated(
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
                            size: 36,
                            borderRadius: 9,
                          ),
                          title: Text(cand.title, maxLines: 1, overflow: TextOverflow.ellipsis),
                          subtitle: Text(
                            cand.username.isEmpty ? 'Sans identifiant' : cand.username,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                          ),
                          trailing: cand.hasTotp
                              ? Text(
                                  'Remplacer 2FA',
                                  style: TextStyle(
                                    fontSize: 11.5,
                                    fontWeight: FontWeight.w600,
                                    color: Colors.orange.shade800,
                                  ),
                                )
                              : const Icon(Icons.chevron_right_rounded),
                          onTap: () => Navigator.of(ctx).pop((
                            action: cand.hasTotp ? 'replace' : 'attach',
                            item: cand,
                          )),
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
    if (choice == null || !mounted) return;
    setState(() {
      row.action = choice.action;
      row.targetItemId = choice.item?.id;
      row.targetItemTitle = choice.item?.title;
      row.targetItemUsername = choice.item?.username;
    });
  }

  Future<void> _applyImport() async {
    if (_busy) return;
    setState(() => _busy = true);
    try {
      final decisions = _rows.map((r) {
        return MobileGoogleAuthDecision(
          action: r.isHotp ? 'skip' : r.action,
          targetItemId: r.targetItemId,
          vaultId: widget.defaultVaultId,
          title: r.displayTitle,
          username: r.account,
          totpUri: r.totpUri,
        );
      }).toList();
      final report = await applyGoogleAuthImport(
        decisions: decisions,
        defaultVaultId: widget.defaultVaultId,
      );
      if (!mounted) return;
      final parts = <String>[];
      if (report.attached > 0) parts.add('${report.attached} associé(s)');
      if (report.replaced > 0) parts.add('${report.replaced} remplacé(s)');
      if (report.created > 0) parts.add('${report.created} créé(s)');
      if (report.skipped > 0) parts.add('${report.skipped} ignoré(s)');
      _snack(parts.isEmpty ? 'Aucun code importé.' : 'Import terminé : ${parts.join(', ')}.');
      Navigator.of(context).pop(true);
    } catch (err) {
      _snack('Import impossible : $err');
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Widget _buildScanStage(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Column(
      children: [
        SizedBox(
          height: MediaQuery.of(context).size.height * 0.44,
          child: Stack(
            fit: StackFit.expand,
            children: [
              Container(
                color: Colors.black,
                child: MobileScanner(
                  controller: _scanner,
                  onDetect: _onCameraDetect,
                  errorBuilder: (_, error) => Center(
                    child: Padding(
                      padding: const EdgeInsets.all(24),
                      child: Column(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          const Icon(Icons.videocam_off_rounded, color: Colors.white70, size: 40),
                          const SizedBox(height: 10),
                          Text(
                            'Caméra indisponible (${error.errorCode.name}). Utilisez une capture d\'écran ci-dessous.',
                            textAlign: TextAlign.center,
                            style: const TextStyle(color: Colors.white, fontSize: 13.5),
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
              Positioned(
                right: 12,
                bottom: 12,
                child: IconButton.filledTonal(
                  style: IconButton.styleFrom(
                    backgroundColor: Colors.black.withValues(alpha: 0.55),
                    foregroundColor: Colors.white,
                  ),
                  icon: Icon(_torchOn ? Icons.flash_on_rounded : Icons.flash_off_rounded, size: 20),
                  onPressed: () async {
                    await _scanner.toggleTorch();
                    if (mounted) setState(() => _torchOn = !_torchOn);
                  },
                ),
              ),
            ],
          ),
        ),
        Expanded(
          child: ListView(
            padding: const EdgeInsets.fromLTRB(20, 18, 20, 24),
            children: [
              const Text(
                'Importer depuis Google Authenticator',
                style: TextStyle(fontSize: 19, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 8),
              Text(
                'Dans Google Authenticator : Menu > Transférer les comptes > Exporter des comptes. Google Authenticator découpe l\'export par lots de 10 comptes : scannez chaque QR code à la suite ou sélectionnez toutes vos captures d\'écran en une fois.',
                style: TextStyle(fontSize: 13.5, color: scheme.onSurfaceVariant, height: 1.35),
              ),
              if (_lastScanFeedback != null) ...[
                const SizedBox(height: 14),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
                  decoration: BoxDecoration(
                    color: scheme.primary.withValues(alpha: 0.12),
                    borderRadius: BorderRadius.circular(12),
                  ),
                  child: Row(
                    children: [
                      Icon(Icons.qr_code_2_rounded, color: scheme.primary, size: 20),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          _lastScanFeedback!,
                          style: TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w600,
                            color: scheme.primary,
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
              const SizedBox(height: 16),
              if (_payloads.isNotEmpty) ...[
                FilledButton.icon(
                  onPressed: _busy ? null : _openPreview,
                  icon: const Icon(Icons.check_circle_outline_rounded, size: 18),
                  label: Text(
                    _hasIncompleteMultiBatch
                        ? 'Vérifier $_detectedEntriesCount codes ($_activeBatchScannedCount/$_activeBatchExpectedSize QR)'
                        : 'Vérifier $_detectedEntriesCount code${_detectedEntriesCount > 1 ? 's' : ''} (${_payloads.length} QR)',
                  ),
                ),
                const SizedBox(height: 10),
              ],
              FilledButton.tonalIcon(
                onPressed: _busy ? null : _pickScreenshots,
                icon: const Icon(Icons.photo_library_outlined, size: 18),
                label: const Text('Choisir des captures d\'écran'),
              ),
            ],
          ),
        ),
      ],
    );
  }

  Widget _buildPreviewStage(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final attachCount = _rows.where((r) => r.action == 'attach' || r.action == 'replace').length;
    final createCount = _rows.where((r) => r.action == 'create').length;
    final skipCount = _rows.where((r) => r.action == 'skip').length;
    final activeTotal = attachCount + createCount;

    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(16, 10, 16, 8),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Wrap(
                spacing: 8,
                runSpacing: 6,
                children: [
                  _SummaryChip(label: '$attachCount à associer', color: Colors.green.shade700),
                  _SummaryChip(label: '$createCount à créer', color: scheme.primary),
                  if (skipCount > 0)
                    _SummaryChip(label: '$skipCount ignoré(s)', color: scheme.onSurfaceVariant),
                ],
              ),
              const SizedBox(height: 8),
              Text(
                'Touchez une ligne pour changer la fiche associée ou ignorer un code.',
                style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant),
              ),
              if (_usedScreenshot) ...[
                const SizedBox(height: 8),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  decoration: BoxDecoration(
                    color: Colors.amber.withValues(alpha: 0.16),
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: Text(
                    'Pensez à supprimer vos captures d\'écran de Photos (et de Supprimés récemment) après l\'import.',
                    style: TextStyle(fontSize: 12, color: Colors.amber.shade900),
                  ),
                ),
              ],
            ],
          ),
        ),
        const Divider(height: 1),
        Expanded(
          child: ListView.separated(
            padding: const EdgeInsets.fromLTRB(0, 4, 0, 20),
            itemCount: _rows.length,
            separatorBuilder: (_, _) => const Divider(height: 1, indent: 16),
            itemBuilder: (_, idx) {
              final row = _rows[idx];
              final (badgeText, badgeColor) = _badgeFor(row, scheme);
              return ListTile(
                title: Text(
                  row.displayTitle,
                  style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15),
                ),
                subtitle: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    if (row.account.isNotEmpty)
                      Text(
                        row.account,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant),
                      ),
                    const SizedBox(height: 4),
                    Text(
                      badgeText,
                      style: TextStyle(
                        fontSize: 12,
                        fontWeight: FontWeight.w600,
                        color: badgeColor,
                      ),
                    ),
                  ],
                ),
                trailing: row.isHotp ? null : const Icon(Icons.chevron_right_rounded, size: 20),
                onTap: () => _editRowTarget(row),
              );
            },
          ),
        ),
        SafeArea(
          top: false,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 12),
            child: SizedBox(
              width: double.infinity,
              child: FilledButton(
                onPressed: (_busy || activeTotal == 0) ? null : _applyImport,
                child: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                      )
                    : Text(
                        activeTotal == 0
                            ? 'Rien à importer'
                            : 'Importer $activeTotal code${activeTotal > 1 ? 's' : ''} 2FA',
                      ),
              ),
            ),
          ),
        ),
      ],
    );
  }

  (String, Color) _badgeFor(_EditableImportRow row, ColorScheme scheme) {
    if (row.isHotp) return ('Code à compteur (HOTP), non pris en charge', scheme.error);
    switch (row.action) {
      case 'attach':
        return ('Associer à « ${row.targetItemTitle ?? 'fiche'} »', Colors.green.shade700);
      case 'replace':
        return ('Remplacer le 2FA de « ${row.targetItemTitle ?? 'fiche'} »', Colors.orange.shade800);
      case 'create':
        return ('Créer une nouvelle fiche', scheme.primary);
      default:
        if (row.originalReason == 'skip_duplicate') {
          return ('Déjà présent sur « ${row.targetItemTitle ?? 'une fiche'} »', scheme.onSurfaceVariant);
        }
        if (row.originalReason == 'skip_has_totp') {
          return ('Ignoré : « ${row.targetItemTitle ?? 'la fiche'} » a déjà un 2FA', Colors.orange.shade800);
        }
        return ('Ignoré', scheme.onSurfaceVariant);
    }
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(
          _inPreview ? 'Vérifier l\'import 2FA' : 'Google Authenticator',
          style: const TextStyle(fontWeight: FontWeight.w700),
        ),
        actions: [
          if (_inPreview)
            TextButton(
              onPressed: _busy
                  ? null
                  : () async {
                      setState(() {
                        _inPreview = false;
                        _lastScanFeedback =
                            '${_payloads.length} QR en mémoire ($_detectedEntriesCount codes). Scannez ou ajoutez les suivants.';
                      });
                      await _scanner.start();
                    },
              child: const Text('+ QR'),
            ),
        ],
      ),
      body: _inPreview ? _buildPreviewStage(context) : _buildScanStage(context),
    );
  }
}

class _SummaryChip extends StatelessWidget {
  final String label;
  final Color color;

  const _SummaryChip({required this.label, required this.color});

  @override
  Widget build(BuildContext context) {
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 5),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.12),
        borderRadius: BorderRadius.circular(999),
      ),
      child: Text(
        label,
        style: TextStyle(fontSize: 12, fontWeight: FontWeight.w700, color: color),
      ),
    );
  }
}

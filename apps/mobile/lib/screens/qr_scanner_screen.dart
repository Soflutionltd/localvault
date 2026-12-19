import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile_scanner/mobile_scanner.dart';

class QrScannerScreen extends StatefulWidget {
  final String title;
  final String stepOne;
  final String stepTwo;
  final bool allowImagePick;
  final bool cameraOnly;

  const QrScannerScreen({
    super.key,
    this.title = 'Scanner le code QR',
    this.stepOne = 'Ouvrez LocalVault sur votre Mac > Réglages > Appareillage.',
    this.stepTwo = 'Utilisez cet appareil photo pour scanner le code QR affiché.',
    this.allowImagePick = false,
    this.cameraOnly = false,
  });

  @override
  State<QrScannerScreen> createState() => _QrScannerScreenState();
}

class _QrScannerScreenState extends State<QrScannerScreen> {
  final MobileScannerController _controller = MobileScannerController(
    formats: const [BarcodeFormat.qrCode],
  );
  bool _handled = false;
  bool _torchOn = false;

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  void _onDetect(BarcodeCapture capture) {
    if (_handled) return;
    for (final barcode in capture.barcodes) {
      final raw = barcode.rawValue?.trim();
      if (raw != null && raw.isNotEmpty) {
        _handled = true;
        HapticFeedback.mediumImpact();
        Navigator.of(context).pop(raw);
        return;
      }
    }
  }

  Future<void> _pickImage() async {
    try {
      final picked = await FilePicker.pickFiles(type: FileType.image);
      final path = picked.firstOrNull?.path;
      if (path == null || !mounted) return;
      final capture = await _controller.analyzeImage(
        path,
        formats: const [BarcodeFormat.qrCode],
      );
      final raw = capture?.barcodes
          .map((b) => b.rawValue?.trim())
          .whereType<String>()
          .firstWhere((v) => v.isNotEmpty, orElse: () => '');
      if (!mounted) return;
      if (raw == null || raw.isEmpty) {
        ScaffoldMessenger.of(context).showSnackBar(
          const SnackBar(content: Text('Aucun QR code détecté sur cette image.')),
        );
        return;
      }
      _handled = true;
      HapticFeedback.mediumImpact();
      Navigator.of(context).pop(raw);
    } catch (err) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(
        SnackBar(content: Text('Lecture de l\'image impossible : $err')),
      );
    }
  }

  Future<void> _pasteManually() async {
    final textCtrl = TextEditingController();
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    if (clip?.text != null && clip!.text!.trim().startsWith('{')) {
      textCtrl.text = clip.text!.trim();
    }
    if (!mounted) {
      textCtrl.dispose();
      return;
    }
    final result = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Coller le code de connexion'),
        content: TextField(
          controller: textCtrl,
          maxLines: 5,
          autocorrect: false,
          decoration: const InputDecoration(
            hintText: '{"endpoint_id": ...}',
            labelText: 'Code copié depuis LocalVault',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Annuler'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(textCtrl.text.trim()),
            child: const Text('Valider'),
          ),
        ],
      ),
    );
    textCtrl.dispose();
    if (!mounted) return;
    if (result != null && result.isNotEmpty) {
      _handled = true;
      Navigator.of(context).pop(result);
    }
  }

  @override
  Widget build(BuildContext context) {
    final french = WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bg = isDark ? const Color(0xFF16181D) : Colors.white;

    return Scaffold(
      backgroundColor: bg,
      body: SafeArea(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // Top bar matching iOS sheet style with pill Cancel button
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 10, 16, 12),
              child: Stack(
                alignment: Alignment.center,
                children: [
                  Text(
                    widget.title,
                    style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w700),
                  ),
                  Align(
                    alignment: Alignment.centerRight,
                    child: TextButton(
                      onPressed: () => Navigator.of(context).pop(),
                      style: TextButton.styleFrom(
                        backgroundColor: isDark
                            ? Colors.white.withValues(alpha: 0.08)
                            : Colors.black.withValues(alpha: 0.05),
                        foregroundColor: scheme.onSurface,
                        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
                        shape: const StadiumBorder(),
                      ),
                      child: Text(french ? 'Annuler' : 'Cancel', style: const TextStyle(fontWeight: FontWeight.w600)),
                    ),
                  ),
                ],
              ),
            ),

            // Square camera viewport with bold white corner viewfinder brackets
            AspectRatio(
              aspectRatio: 1.0,
              child: Stack(
                fit: StackFit.expand,
                children: [
                  ColoredBox(
                    color: Colors.black,
                    child: MobileScanner(
                      controller: _controller,
                      onDetect: _onDetect,
                      errorBuilder: (context, error) {
                        return Center(
                          child: Padding(
                            padding: const EdgeInsets.all(24),
                            child: Column(
                              mainAxisSize: MainAxisSize.min,
                              children: [
                                const Icon(Icons.videocam_off_rounded, color: Colors.white70, size: 44),
                                const SizedBox(height: 10),
                                Text(
                                  french ? 'Accès caméra indisponible (${error.errorCode.name}).' : 'Camera unavailable (${error.errorCode.name}).',
                                  textAlign: TextAlign.center,
                                  style: const TextStyle(color: Colors.white, fontSize: 14),
                                ),
                                const SizedBox(height: 14),
                                if (!widget.cameraOnly) FilledButton.icon(
                                  onPressed: _pasteManually,
                                  icon: const Icon(Icons.paste_rounded, size: 18),
                                  label: const Text('Coller le code'),
                                ),
                              ],
                            ),
                          ),
                        );
                      },
                    ),
                  ),
                  IgnorePointer(
                    child: Padding(
                      padding: const EdgeInsets.all(42),
                      child: CustomPaint(painter: _CornerBracketsPainter()),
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
                      tooltip: _torchOn
                          ? (french ? 'Éteindre la torche' : 'Turn off flashlight')
                          : (french ? 'Allumer la torche' : 'Turn on flashlight'),
                      icon: Icon(_torchOn ? Icons.flash_on_rounded : Icons.flash_off_rounded, size: 20),
                      onPressed: () async {
                        await _controller.toggleTorch();
                        if (mounted) setState(() => _torchOn = !_torchOn);
                      },
                    ),
                  ),
                ],
              ),
            ),

            // Clean instructions below camera
            Expanded(
              child: SingleChildScrollView(
                padding: const EdgeInsets.fromLTRB(22, 22, 22, 16),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      widget.title,
                      style: Theme.of(context).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w700),
                    ),
                    const SizedBox(height: 16),
                    _StepRow(number: '1', text: widget.stepOne, scheme: scheme),
                    const SizedBox(height: 12),
                    _StepRow(number: '2', text: widget.stepTwo, scheme: scheme),
                    const SizedBox(height: 20),
                    if (widget.allowImagePick) ...[
                      Center(
                        child: FilledButton.tonalIcon(
                          onPressed: _pickImage,
                          icon: const Icon(Icons.photo_library_outlined, size: 18),
                          label: const Text('Choisir une capture d\'écran'),
                        ),
                      ),
                      const SizedBox(height: 8),
                    ],
                    if (!widget.cameraOnly) Center(
                      child: TextButton.icon(
                        onPressed: _pasteManually,
                        icon: const Icon(Icons.paste_rounded, size: 18),
                        label: const Text('Coller le code manuellement'),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _StepRow extends StatelessWidget {
  final String number;
  final String text;
  final ColorScheme scheme;

  const _StepRow({required this.number, required this.text, required this.scheme});

  @override
  Widget build(BuildContext context) {
    return Row(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Container(
          width: 24,
          height: 24,
          alignment: Alignment.center,
          decoration: BoxDecoration(
            color: scheme.primary.withValues(alpha: 0.14),
            shape: BoxShape.circle,
          ),
          child: Text(
            number,
            style: TextStyle(
              color: scheme.primary,
              fontWeight: FontWeight.w700,
              fontSize: 13,
            ),
          ),
        ),
        const SizedBox(width: 12),
        Expanded(
          child: Text(
            text,
            style: TextStyle(fontSize: 15, height: 1.35, color: scheme.onSurface),
          ),
        ),
      ],
    );
  }
}

class _CornerBracketsPainter extends CustomPainter {
  @override
  void paint(Canvas canvas, Size size) {
    const len = 36.0;
    const radius = 8.0;
    final shadowPaint = Paint()
      ..color = Colors.black.withValues(alpha: 0.35)
      ..strokeWidth = 8.5
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;
    final whitePaint = Paint()
      ..color = Colors.white
      ..strokeWidth = 5.5
      ..strokeCap = StrokeCap.round
      ..style = PaintingStyle.stroke;

    final path = Path()
      // Top-left
      ..moveTo(0, len)
      ..lineTo(0, radius)
      ..quadraticBezierTo(0, 0, radius, 0)
      ..lineTo(len, 0)
      // Top-right
      ..moveTo(size.width - len, 0)
      ..lineTo(size.width - radius, 0)
      ..quadraticBezierTo(size.width, 0, size.width, radius)
      ..lineTo(size.width, len)
      // Bottom-left
      ..moveTo(0, size.height - len)
      ..lineTo(0, size.height - radius)
      ..quadraticBezierTo(0, size.height, radius, size.height)
      ..lineTo(len, size.height)
      // Bottom-right
      ..moveTo(size.width - len, size.height)
      ..lineTo(size.width - radius, size.height)
      ..quadraticBezierTo(size.width, size.height, size.width, size.height - radius)
      ..lineTo(size.width, size.height - len);

    canvas.drawPath(path, shadowPaint);
    canvas.drawPath(path, whitePaint);
  }

  @override
  bool shouldRepaint(covariant CustomPainter oldDelegate) => false;
}

import 'package:material_ui/material_ui.dart';

/// How the badge of one payment network is drawn: a word on a plain background, or two
/// overlapping circles on a light one.
class _NetworkMark {
  final String label;
  final Color background;
  final String? text;
  final double textScale;
  final bool italic;
  final Color? leftCircle;
  final Color? rightCircle;
  final Color? overlap;

  const _NetworkMark.text(
    this.label,
    this.background,
    String this.text, {
    this.textScale = 0.3,
    this.italic = false,
  }) : leftCircle = null,
       rightCircle = null,
       overlap = null;

  const _NetworkMark.circles(
    this.label,
    Color this.leftCircle,
    Color this.rightCircle,
    Color this.overlap,
  ) : background = const Color(0xFFF0F0F2),
      text = null,
      textScale = 0,
      italic = false;
}

/// Keyed on the stable network names of `vault_core::CardNetwork::as_str`.
const Map<String, _NetworkMark> _networkMarks = {
  'visa': _NetworkMark.text('Visa', Color(0xFF1434CB), 'VISA', italic: true),
  'mastercard': _NetworkMark.circles('Mastercard', Color(0xFFEB001B), Color(0xFFF79E1B), Color(0xFFFF5F00)),
  'maestro': _NetworkMark.circles('Maestro', Color(0xFFEB001B), Color(0xFF00A2E5), Color(0xFF7375CF)),
  'amex': _NetworkMark.text('American Express', Color(0xFF016FD0), 'AMEX'),
  'discover': _NetworkMark.text('Discover', Color(0xFFFF6000), 'DISCOVER', textScale: 0.2),
  'diners': _NetworkMark.text('Diners Club', Color(0xFF0079BE), 'DINERS', textScale: 0.2),
  'jcb': _NetworkMark.text('JCB', Color(0xFF0B4EA2), 'JCB'),
  'unionpay': _NetworkMark.text('UnionPay', Color(0xFFD10429), 'UnionPay', textScale: 0.2),
};

/// The logo of a payment network, drawn without any image, in place of the generic card icon
/// of a list. A network this app does not draw shows [fallback] instead.
class CardNetworkBadge extends StatelessWidget {
  final String network;
  final Widget fallback;
  final double size;
  final double borderRadius;

  const CardNetworkBadge({
    super.key,
    required this.network,
    required this.fallback,
    this.size = 40,
    this.borderRadius = 11,
  });

  @override
  Widget build(BuildContext context) {
    final mark = _networkMarks[network];
    if (mark == null) return fallback;
    final text = mark.text;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Semantics(
      label: mark.label,
      child: Container(
        width: size,
        height: size,
        clipBehavior: Clip.antiAlias,
        decoration: BoxDecoration(
          color: mark.background,
          borderRadius: BorderRadius.circular(borderRadius),
          border: text == null
              ? Border.all(
                  color: isDark ? Colors.white.withValues(alpha: 0.14) : Colors.black.withValues(alpha: 0.08),
                )
              : null,
        ),
        alignment: Alignment.center,
        child: text == null
            ? CustomPaint(
                size: Size.square(size),
                painter: _OverlappingCirclesPainter(mark.leftCircle!, mark.rightCircle!, mark.overlap!),
              )
            : Padding(
                padding: EdgeInsets.symmetric(horizontal: size * 0.08),
                child: FittedBox(
                  fit: BoxFit.scaleDown,
                  child: ExcludeSemantics(
                    child: Text(
                      text,
                      maxLines: 1,
                      style: TextStyle(
                        color: Colors.white,
                        fontWeight: FontWeight.w800,
                        fontStyle: mark.italic ? FontStyle.italic : FontStyle.normal,
                        fontSize: size * mark.textScale,
                        height: 1.0,
                      ),
                    ),
                  ),
                ),
              ),
      ),
    );
  }
}

class _OverlappingCirclesPainter extends CustomPainter {
  final Color left;
  final Color right;
  final Color overlap;

  const _OverlappingCirclesPainter(this.left, this.right, this.overlap);

  @override
  void paint(Canvas canvas, Size size) {
    final radius = size.shortestSide * 0.25;
    final center = size.center(Offset.zero);
    final leftCircle = Path()..addOval(Rect.fromCircle(center: center.translate(-radius * 0.6, 0), radius: radius));
    final rightCircle = Path()..addOval(Rect.fromCircle(center: center.translate(radius * 0.6, 0), radius: radius));
    canvas.drawPath(leftCircle, Paint()..color = left);
    canvas.drawPath(rightCircle, Paint()..color = right);
    canvas.drawPath(Path.combine(PathOperation.intersect, leftCircle, rightCircle), Paint()..color = overlap);
  }

  @override
  bool shouldRepaint(_OverlappingCirclesPainter oldDelegate) =>
      oldDelegate.left != left || oldDelegate.right != right || oldDelegate.overlap != overlap;
}

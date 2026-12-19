import 'package:flutter/widgets.dart';

import '../../backend/models.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';

/// The connection drawn as a tiny route between two points, one shape per
/// way of being connected.
///
/// * direct: one unbroken line.
/// * relay: the line is dashed and passes through a waypoint (the server).
/// * Bluetooth: the line is dashed and passes through the Bluetooth rune.
/// * offline: the line stops short and the far point is hollow.
///
/// A dashed line always means "slower".
///
/// The shape carries the state on its own, so it still reads without colour
/// (colour-blind users, monochrome notification icons, a quick glance).
class RouteGlyph extends StatelessWidget {
  const RouteGlyph(this.connection, {super.key, this.width = 30, this.color});

  final PeerConnection connection;
  final double width;
  final Color? color;

  @override
  Widget build(BuildContext context) {
    return CustomPaint(
      size: Size(width, 12),
      painter: _RoutePainter(connection, color ?? context.fb.route(connection)),
    );
  }
}

class _RoutePainter extends CustomPainter {
  _RoutePainter(this.connection, this.color);

  final PeerConnection connection;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    const r = 2.6;
    final y = size.height / 2;
    final a = Offset(r, y);
    final b = Offset(size.width - r, y);
    final fill = Paint()..color = color;
    final stroke = Paint()
      ..color = color
      ..style = PaintingStyle.stroke
      ..strokeWidth = 1.6
      ..strokeCap = StrokeCap.round;

    canvas.drawCircle(a, r, fill);
    switch (connection) {
      case PeerConnection.direct:
        canvas.drawLine(a, b, stroke);
        canvas.drawCircle(b, r, fill);
      case PeerConnection.relay:
        final mid = Offset(size.width / 2, y);
        _dashed(
          canvas,
          Offset(a.dx + r + 1.5, y),
          Offset(mid.dx - 4.2, y),
          stroke,
        );
        _dashed(
          canvas,
          Offset(mid.dx + 4.2, y),
          Offset(b.dx - r - 1.5, y),
          stroke,
        );
        canvas.drawCircle(mid, 2.4, stroke);
        canvas.drawCircle(b, r, fill);
      case PeerConnection.bluetooth:
        final mid = Offset(size.width / 2, y);
        _dashed(
          canvas,
          Offset(a.dx + r + 1.5, y),
          Offset(mid.dx - 4.6, y),
          stroke,
        );
        _dashed(
          canvas,
          Offset(mid.dx + 4.6, y),
          Offset(b.dx - r - 1.5, y),
          stroke,
        );
        // The rune: a vertical stroke with two arrowheads on its right,
        // whose tails cross to the left.
        const w = 2.8;
        final h = (size.height / 2 - 0.8).clamp(0.0, 5.2);
        final rune = Path()
          ..moveTo(mid.dx - w, y - h / 2)
          ..lineTo(mid.dx + w, y + h / 2)
          ..lineTo(mid.dx, y + h)
          ..lineTo(mid.dx, y - h)
          ..lineTo(mid.dx + w, y - h / 2)
          ..lineTo(mid.dx - w, y + h / 2);
        canvas.drawPath(
          rune,
          Paint()
            ..color = color
            ..style = PaintingStyle.stroke
            ..strokeWidth = 1.3
            ..strokeCap = StrokeCap.round
            ..strokeJoin = StrokeJoin.round,
        );
        canvas.drawCircle(b, r, fill);
      case PeerConnection.offline:
        canvas.drawLine(a, Offset(a.dx + size.width * 0.24, y), stroke);
        canvas.drawCircle(b, r - 0.8, stroke);
    }
  }

  void _dashed(Canvas canvas, Offset from, Offset to, Paint paint) {
    const dash = 2.2;
    const gap = 2.6;
    var x = from.dx;
    while (x < to.dx) {
      final end = (x + dash).clamp(from.dx, to.dx);
      canvas.drawLine(Offset(x, from.dy), Offset(end, from.dy), paint);
      x += dash + gap;
    }
  }

  @override
  bool shouldRepaint(_RoutePainter old) =>
      old.connection != connection || old.color != color;
}

String routeLabel(L10n l, PeerConnection c) => switch (c) {
  PeerConnection.direct => l.routeDirect,
  PeerConnection.relay => l.routeRelay,
  PeerConnection.bluetooth => l.routeBluetooth,
  PeerConnection.offline => l.routeOffline,
};

/// Glyph plus its word, in the state colour.
class RouteBadge extends StatelessWidget {
  const RouteBadge(this.connection, {super.key, this.dense = false});

  final PeerConnection connection;
  final bool dense;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final color = context.fb.route(connection);
    return Semantics(
      label: routeLabel(l, connection),
      excludeSemantics: true,
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          RouteGlyph(connection, width: dense ? 24 : 30),
          SizedBox(width: dense ? 5 : 7),
          Text(
            routeLabel(l, connection),
            style: context.text.labelMedium!.copyWith(color: color),
          ),
        ],
      ),
    );
  }
}

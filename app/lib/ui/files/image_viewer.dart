import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import 'file_actions.dart';
import 'file_kind.dart';
import 'safe_image.dart';

/// Full-screen picture viewer: pinch or scroll to zoom, double-tap to zoom
/// in and out, swipe (or the arrow buttons and keys on a computer) to move
/// between the pictures on the timeline. A single tap on the picture closes
/// it, unless it is zoomed in (then a tap is most likely the end of looking
/// around, and closing would lose the place).
///
/// Decoding uses Flutter's own image codecs only; a picture they cannot
/// read offers the system's viewer instead.
class ImageViewer extends StatefulWidget {
  const ImageViewer({super.key, required this.initial});

  final ItemId initial;

  static Future<void> show(BuildContext context, FileItem item) =>
      Navigator.of(context).push(
        PageRouteBuilder<void>(
          opaque: true,
          transitionDuration: const Duration(milliseconds: 160),
          reverseTransitionDuration: const Duration(milliseconds: 120),
          pageBuilder: (context, _, _) => ImageViewer(initial: item.id),
          transitionsBuilder: (context, animation, _, child) =>
              FadeTransition(opacity: animation, child: child),
        ),
      );

  @override
  State<ImageViewer> createState() => _ImageViewerState();
}

/// Pictures on the timeline that this device has the bytes for, oldest
/// first (the timeline's order).
List<FileItem> viewableImages(List<TimelineItem> items) => [
  for (final item in items)
    if (item is FileItem &&
        viewablePath(item) != null &&
        isImageFile(item.name, item.mime))
      item,
];

class _ImageViewerState extends State<ImageViewer> {
  PageController? _pages;
  late ItemId _current = widget.initial;
  bool _zoomed = false;
  final _focus = FocusNode();

  @override
  void dispose() {
    _pages?.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _go(List<FileItem> images, int delta) {
    final index = images.indexWhere((f) => f.id == _current);
    final next = index + delta;
    if (index < 0 || next < 0 || next >= images.length) return;
    _pages?.animateToPage(
      next,
      duration: const Duration(milliseconds: 220),
      curve: Curves.easeOutCubic,
    );
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final desktop = AppScope.platformOf(context).isDesktop;
    final images = viewableImages(app.items);
    var index = images.indexWhere((f) => f.id == _current);
    if (index < 0) {
      // The picture was deleted (here or on another device).
      if (images.isEmpty) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) Navigator.of(context).maybePop();
        });
        return const ColoredBox(color: Colors.black);
      }
      index = 0;
      _current = images.first.id;
    }
    _pages ??= PageController(initialPage: index);
    final item = images[index];
    final received = receivedFile(item) != null;

    const iconColor = Colors.white;
    final bar = Material(
      color: Colors.black.withValues(alpha: 0.55),
      child: SafeArea(
        bottom: false,
        child: SizedBox(
          height: 52,
          child: Row(
            children: [
              IconButton(
                tooltip: l.close,
                color: iconColor,
                onPressed: () => Navigator.of(context).maybePop(),
                icon: const Icon(Icons.close_rounded),
              ),
              const SizedBox(width: 4),
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      item.displayName,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.titleSmall!.copyWith(
                        color: iconColor,
                      ),
                    ),
                    Text(
                      images.length > 1
                          ? '${l.imageCounter(index + 1, images.length)} · '
                                '${formatBytes(item.size)}'
                          : formatBytes(item.size),
                      style: context.text.labelSmall!.copyWith(
                        color: Colors.white70,
                      ),
                    ),
                  ],
                ),
              ),
              if (received) ...[
                IconButton(
                  tooltip: desktop ? l.fileSaveAs : l.fileSave,
                  color: iconColor,
                  onPressed: () => FileActions.save(context, item),
                  icon: Icon(
                    desktop ? Icons.save_alt_rounded : Icons.download_rounded,
                  ),
                ),
                IconButton(
                  tooltip: l.fileOpenWith,
                  color: iconColor,
                  onPressed: () => FileActions.openWith(context, item),
                  icon: const Icon(Icons.open_in_new_rounded),
                ),
              ],
              const SizedBox(width: 4),
            ],
          ),
        ),
      ),
    );

    final pages = PageView.builder(
      controller: _pages,
      physics: _zoomed
          ? const NeverScrollableScrollPhysics()
          : const PageScrollPhysics(),
      itemCount: images.length,
      onPageChanged: (i) => setState(() {
        _current = images[i].id;
        _zoomed = false;
      }),
      itemBuilder: (context, i) => _ZoomableImage(
        key: ValueKey(images[i].id),
        item: images[i],
        onZoomChanged: (zoomed) {
          if (zoomed != _zoomed) setState(() => _zoomed = zoomed);
        },
        onClose: () => Navigator.of(context).maybePop(),
      ),
    );

    Widget arrow(IconData icon, String tip, int delta, bool enabled) =>
        IconButton.filledTonal(
          tooltip: tip,
          onPressed: enabled ? () => _go(images, delta) : null,
          style: IconButton.styleFrom(
            backgroundColor: Colors.black54,
            foregroundColor: Colors.white,
            disabledBackgroundColor: Colors.transparent,
            disabledForegroundColor: Colors.transparent,
            minimumSize: const Size(44, 44),
          ),
          icon: Icon(icon),
        );

    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.arrowLeft): () =>
            _go(images, -1),
        const SingleActivator(LogicalKeyboardKey.arrowRight): () =>
            _go(images, 1),
        const SingleActivator(LogicalKeyboardKey.escape): () =>
            Navigator.of(context).maybePop(),
      },
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        child: Scaffold(
          key: const ValueKey('image-viewer'),
          backgroundColor: Colors.black,
          body: Stack(
            children: [
              Positioned.fill(child: pages),
              Positioned(left: 0, right: 0, top: 0, child: bar),
              if (desktop && images.length > 1) ...[
                Positioned(
                  left: 12,
                  top: 0,
                  bottom: 0,
                  child: Center(
                    child: arrow(
                      Icons.chevron_left_rounded,
                      l.imagePrevious,
                      -1,
                      index > 0,
                    ),
                  ),
                ),
                Positioned(
                  right: 12,
                  top: 0,
                  bottom: 0,
                  child: Center(
                    child: arrow(
                      Icons.chevron_right_rounded,
                      l.imageNext,
                      1,
                      index < images.length - 1,
                    ),
                  ),
                ),
              ],
            ],
          ),
        ),
      ),
    );
  }
}

class _ZoomableImage extends StatefulWidget {
  const _ZoomableImage({
    super.key,
    required this.item,
    required this.onZoomChanged,
    required this.onClose,
  });

  final FileItem item;
  final ValueChanged<bool> onZoomChanged;

  /// A single tap while not zoomed in.
  final VoidCallback onClose;

  @override
  State<_ZoomableImage> createState() => _ZoomableImageState();
}

class _ZoomableImageState extends State<_ZoomableImage>
    with SingleTickerProviderStateMixin {
  final _transform = TransformationController();
  late final _animation = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 200),
  );
  Animation<Matrix4>? _zoomAnimation;
  TapDownDetails? _doubleTap;
  bool _zoomed = false;

  @override
  void initState() {
    super.initState();
    _transform.addListener(_reportZoom);
    _animation.addListener(() {
      final animation = _zoomAnimation;
      if (animation != null) _transform.value = animation.value;
    });
  }

  @override
  void dispose() {
    _transform.dispose();
    _animation.dispose();
    super.dispose();
  }

  void _reportZoom() {
    final zoomed = _transform.value.getMaxScaleOnAxis() > 1.01;
    if (zoomed != _zoomed) {
      _zoomed = zoomed;
      widget.onZoomChanged(zoomed);
    }
  }

  void _toggleZoom() {
    final Matrix4 target;
    if (_zoomed) {
      target = Matrix4.identity();
    } else {
      final at = _doubleTap?.localPosition ?? Offset.zero;
      const scale = 2.5;
      target = Matrix4.identity()
        ..translateByDouble(-at.dx * (scale - 1), -at.dy * (scale - 1), 0, 1)
        ..scaleByDouble(scale, scale, 1, 1);
    }
    _zoomAnimation = Matrix4Tween(
      begin: _transform.value,
      end: target,
    ).animate(CurvedAnimation(parent: _animation, curve: Curves.easeOut));
    _animation.forward(from: 0);
  }

  @override
  Widget build(BuildContext context) {
    final path = viewablePath(widget.item)!;
    final view = MediaQuery.of(context);
    // Decode at most about twice the screen's size: enough detail to zoom
    // in, without holding a 50-megapixel bitmap in memory.
    final longSide = math.max(view.size.width, view.size.height);
    final decodeWidth = math
        .min(4096, longSide * view.devicePixelRatio * 2)
        .round();
    // A single tap waits out the double-tap window first, so a double tap
    // only zooms and never closes. Drags (panning, swiping to the next
    // picture) and pinches are not taps.
    return GestureDetector(
      key: const ValueKey('image-viewer-picture'),
      onTap: () {
        if (!_zoomed && !_animation.isAnimating) widget.onClose();
      },
      onDoubleTapDown: (details) => _doubleTap = details,
      onDoubleTap: _toggleZoom,
      child: InteractiveViewer(
        transformationController: _transform,
        minScale: 1,
        maxScale: 8,
        child: SizedBox.expand(
          child: SafeImage(
            path: path,
            fit: BoxFit.contain,
            cacheWidth: decodeWidth,
            semanticLabel: widget.item.displayName,
            fallback: _Unreadable(item: widget.item),
          ),
        ),
      ),
    );
  }
}

/// A picture Flutter cannot decode (an unusual format, or damaged).
class _Unreadable extends StatelessWidget {
  const _Unreadable({required this.item});

  final FileItem item;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final file = receivedFile(item);
    return Center(
      child: Padding(
        padding: const EdgeInsets.all(32),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(
              Icons.broken_image_outlined,
              color: Colors.white54,
              size: 48,
            ),
            const SizedBox(height: 12),
            Text(
              l.imageUnreadable,
              textAlign: TextAlign.center,
              style: context.text.bodyMedium!.copyWith(color: Colors.white70),
            ),
            if (file != null) ...[
              const SizedBox(height: 16),
              OutlinedButton(
                style: OutlinedButton.styleFrom(
                  foregroundColor: Colors.white,
                  side: const BorderSide(color: Colors.white38),
                ),
                onPressed: () => FileActions.preview(context, item, file),
                child: Text(l.imageOpenInSystem),
              ),
            ],
          ],
        ),
      ),
    );
  }
}

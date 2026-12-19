import 'dart:io';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../backend/backend.dart';
import '../../l10n/gen/l10n.dart';
import '../../theme/theme.dart';
import '../format.dart';
import '../scope.dart';
import '../timeline/entry_actions.dart';
import '../widgets/action_menu.dart';
import 'file_actions.dart';
import 'file_kind.dart';
import 'safe_image.dart';

/// The [Hero] tag a picture's thumbnail on the timeline shares with the
/// viewer, so opening zooms the picture out of its thumbnail and closing
/// puts it back.
Object pictureHeroTag(ItemId id) => ('picture', id);

/// Full-screen picture viewer: pinch or scroll to zoom, double-tap to zoom
/// in and out, swipe (or the arrow buttons and keys on a computer) to move
/// between the pictures of the conversation it was opened from. A single tap on the picture closes
/// it, unless it is zoomed in (then a tap is most likely the end of looking
/// around, and closing would lose the place); on a touch screen a swipe up
/// or down closes it too. Right-click or long-press opens the picture's
/// menu (the same actions as its "…" on the timeline).
///
/// Opening is instant: the picture grows out of its thumbnail showing the
/// thumbnail's already decoded image, and the sharp one replaces it as soon
/// as it is decoded (off the UI thread). Decoding uses Flutter's own image
/// codecs only; a picture they cannot read offers the system's viewer
/// instead.
class ImageViewer extends StatefulWidget {
  const ImageViewer({super.key, required this.initial});

  final ItemId initial;

  static Future<void> show(BuildContext context, FileItem item) =>
      _showViewer(context, ImageViewer(initial: item.id));

  @override
  State<ImageViewer> createState() => _ImageViewerState();
}

/// Pushes a viewer. The root navigator: on a phone the timeline sits in the
/// conversations tab's own navigator, and the viewer covers the tab bar too.
Future<void> _showViewer(BuildContext context, Widget viewer) =>
    Navigator.of(context, rootNavigator: true).push(
      PageRouteBuilder<void>(
        // The timeline stays visible behind the black, which fades in
        // while the picture flies; a swipe away fades it out again.
        opaque: false,
        transitionDuration: const Duration(milliseconds: 220),
        reverseTransitionDuration: const Duration(milliseconds: 180),
        pageBuilder: (context, _, _) => viewer,
        transitionsBuilder: (context, animation, _, child) => FadeTransition(
          opacity: CurvedAnimation(parent: animation, curve: Curves.easeOut),
          child: child,
        ),
      ),
    );

/// A picture staged in the send box, large, to check it is the right one:
/// zoom like [ImageViewer], a tap on the picture, the close button or Esc
/// closes it. One picture, and nothing that acts on it (it is not a message
/// yet): no menu, no saving. Decoded behind [safeToDecode] like any other.
class StagedPictureViewer extends StatefulWidget {
  const StagedPictureViewer({super.key, required this.path});

  final String path;

  static Future<void> show(BuildContext context, String path) =>
      _showViewer(context, StagedPictureViewer(path: path));

  @override
  State<StagedPictureViewer> createState() => _StagedPictureViewerState();
}

class _StagedPictureViewerState extends State<StagedPictureViewer> {
  final _focus = FocusNode();
  late final String _name = fileNameOf(widget.path);
  late final int? _size = _sizeOf(widget.path);

  static int? _sizeOf(String path) {
    try {
      return File(path).lengthSync();
    } on FileSystemException {
      return null;
    }
  }

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  void _close() => Navigator.of(context).maybePop();

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final size = _size;
    return CallbackShortcuts(
      bindings: {const SingleActivator(LogicalKeyboardKey.escape): _close},
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        child: Scaffold(
          key: const ValueKey('staged-viewer'),
          backgroundColor: Colors.black,
          body: Stack(
            children: [
              Positioned.fill(
                child: _ZoomableImage(
                  path: widget.path,
                  label: _name,
                  onZoomChanged: (_) {},
                  onClose: _close,
                ),
              ),
              Positioned(
                left: 0,
                right: 0,
                top: 0,
                child: _ViewerBar(
                  title: _name,
                  subtitle: size == null ? null : formatBytes(size),
                  onClose: _close,
                  closeTooltip: l.close,
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// The viewer's top bar: close, the picture's name and one line under it,
/// then [actions].
class _ViewerBar extends StatelessWidget {
  const _ViewerBar({
    required this.title,
    required this.subtitle,
    required this.onClose,
    required this.closeTooltip,
    this.actions = const [],
  });

  final String title;
  final String? subtitle;
  final VoidCallback onClose;
  final String closeTooltip;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    const iconColor = Colors.white;
    final subtitle = this.subtitle;
    return Material(
      color: Colors.black.withValues(alpha: 0.55),
      child: SafeArea(
        bottom: false,
        child: SizedBox(
          height: 52,
          child: Row(
            children: [
              IconButton(
                tooltip: closeTooltip,
                color: iconColor,
                onPressed: onClose,
                icon: const Icon(Icons.close_rounded),
              ),
              const SizedBox(width: 4),
              Expanded(
                child: Column(
                  mainAxisAlignment: MainAxisAlignment.center,
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      title,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: context.text.titleSmall!.copyWith(
                        color: iconColor,
                      ),
                    ),
                    if (subtitle != null)
                      Text(
                        subtitle,
                        style: context.text.labelSmall!.copyWith(
                          color: Colors.white70,
                        ),
                      ),
                  ],
                ),
              ),
              ...actions,
              const SizedBox(width: 4),
            ],
          ),
        ),
      ),
    );
  }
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

/// The longest side the sharp picture is decoded at: about twice the
/// screen's size, enough detail to zoom in without holding a 50-megapixel
/// bitmap in memory.
int _fullSide(MediaQueryData view) {
  final longSide = math.max(view.size.width, view.size.height);
  return math.min(4096, longSide * view.devicePixelRatio * 2).round();
}

/// The sharp picture, at most [side] pixels wide and high (both are
/// bounded, so a very tall picture is not decoded at full height).
ImageProvider _fullImage(String path, int side) => ResizeImage(
  FileImage(File(path)),
  width: side,
  height: side,
  policy: ResizeImagePolicy.fit,
);

/// How far a swipe up or down has to go (or how fast) to close.
const _dismissDistance = 120.0;
const _dismissVelocity = 800.0;

class _ImageViewerState extends State<ImageViewer>
    with SingleTickerProviderStateMixin {
  PageController? _pages;
  late ItemId _current = widget.initial;
  bool _zoomed = false;
  final _focus = FocusNode();

  /// Swipe to close (touch screens): how far the picture has been dragged,
  /// and the spring that brings it back when the swipe was too short.
  double _drag = 0;
  int _pointers = 0;
  late final AnimationController _dragBack =
      AnimationController(
        vsync: this,
        duration: const Duration(milliseconds: 180),
      )..addListener(
        () => setState(() => _drag = _dragFrom * (1 - _dragBack.value)),
      );
  double _dragFrom = 0;

  @override
  void dispose() {
    _pages?.dispose();
    _focus.dispose();
    _dragBack.dispose();
    super.dispose();
  }

  void _close() => Navigator.of(context).maybePop();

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

  /// Starts decoding the pictures either side, so swiping to them shows
  /// them sharp at once.
  void _warmNeighbours(List<FileItem> images, int index) {
    final side = _fullSide(MediaQuery.of(context));
    for (final i in [index - 1, index + 1]) {
      if (i < 0 || i >= images.length) continue;
      final path = viewablePath(images[i])!;
      if (knownSafeToDecode(path) == true) {
        precacheImage(_fullImage(path, side), context, onError: (_, _) {});
      }
    }
  }

  void _menu(FileItem item, Rect anchor) => showActionMenu(
    context,
    anchor: anchor,
    actions: entryActions(context, item),
  );

  void _dragUpdate(DragUpdateDetails details) {
    // Two fingers are a pinch, not a swipe.
    if (_pointers > 1) return;
    _dragBack.stop();
    setState(() => _drag += details.delta.dy);
  }

  void _dragEnd(DragEndDetails details) {
    final velocity = details.primaryVelocity ?? 0;
    if (_drag.abs() > _dismissDistance || velocity.abs() > _dismissVelocity) {
      _close();
      return;
    }
    _dragFrom = _drag;
    _dragBack.forward(from: 0);
  }

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final app = AppScope.of(context);
    final desktop = AppScope.platformOf(context).isDesktop;
    // The pictures of the conversation on screen; one opened from somewhere
    // else moves among all of them.
    var images = viewableImages(app.openItems);
    if (!images.any((f) => f.id == _current)) {
      final everywhere = viewableImages(app.items);
      if (everywhere.any((f) => f.id == _current)) images = everywhere;
    }
    var index = images.indexWhere((f) => f.id == _current);
    if (index < 0) {
      // The picture was deleted (here or on another device).
      if (images.isEmpty) {
        WidgetsBinding.instance.addPostFrameCallback((_) {
          if (mounted) Navigator.of(context).maybePop();
        });
        return const SizedBox.shrink();
      }
      index = 0;
      _current = images.first.id;
    }
    if (_pages == null) {
      _pages = PageController(initialPage: index);
      final first = index;
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _warmNeighbours(images, first);
      });
    }
    final item = images[index];
    // Received, or a pasted picture sent from this computer ([keptFile]).
    final received = keptFile(item, desktop: desktop) != null;
    final height = MediaQuery.sizeOf(context).height;
    // 0 at rest, 1 when the picture has been dragged half the screen away.
    final away = (_drag.abs() / (height / 2)).clamp(0.0, 1.0);

    const iconColor = Colors.white;
    final bar = _ViewerBar(
      title: item.displayName,
      subtitle: images.length > 1
          ? '${l.imageCounter(index + 1, images.length)} · '
                '${formatBytes(item.size)}'
          : formatBytes(item.size),
      onClose: _close,
      closeTooltip: l.close,
      actions: [
        if (received)
          IconButton(
            tooltip: desktop ? l.fileSaveAs : l.fileSave,
            color: iconColor,
            onPressed: () => FileActions.save(context, item),
            icon: Icon(
              desktop ? Icons.save_alt_rounded : Icons.download_rounded,
            ),
          ),
        Builder(
          builder: (button) => IconButton(
            key: const ValueKey('image-viewer-more'),
            tooltip: l.moreActions,
            color: iconColor,
            onPressed: () => _menu(item, globalRectOf(button)),
            icon: const Icon(Icons.more_horiz_rounded),
          ),
        ),
      ],
    );

    final pages = PageView.builder(
      controller: _pages,
      physics: _zoomed
          ? const NeverScrollableScrollPhysics()
          : const PageScrollPhysics(),
      itemCount: images.length,
      onPageChanged: (i) {
        setState(() {
          _current = images[i].id;
          _zoomed = false;
        });
        _warmNeighbours(images, i);
      },
      itemBuilder: (context, i) => _ZoomableImage(
        key: ValueKey(images[i].id),
        path: viewablePath(images[i])!,
        label: images[i].displayName,
        heroTag: pictureHeroTag(images[i].id),
        unreadableItem: images[i],
        onZoomChanged: (zoomed) {
          if (zoomed != _zoomed) setState(() => _zoomed = zoomed);
        },
        onClose: _close,
        onMenu: (at) => _menu(images[i], at & Size.zero),
      ),
    );

    // Swipe up or down to close, with a finger only (a mouse drag or a
    // trackpad is not a swipe), and not while zoomed in (then a drag pans).
    final swipeable = Listener(
      onPointerDown: (_) => _pointers++,
      onPointerUp: (_) => _pointers--,
      onPointerCancel: (_) => _pointers--,
      child: GestureDetector(
        supportedDevices: const {PointerDeviceKind.touch},
        onVerticalDragUpdate: _zoomed ? null : _dragUpdate,
        onVerticalDragEnd: _zoomed ? null : _dragEnd,
        child: Transform.translate(
          offset: Offset(0, _drag),
          child: Transform.scale(scale: 1 - away * 0.2, child: pages),
        ),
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

    final chrome = 1 - away;
    return CallbackShortcuts(
      bindings: {
        const SingleActivator(LogicalKeyboardKey.arrowLeft): () =>
            _go(images, -1),
        const SingleActivator(LogicalKeyboardKey.arrowRight): () =>
            _go(images, 1),
        const SingleActivator(LogicalKeyboardKey.escape): _close,
      },
      child: Focus(
        focusNode: _focus,
        autofocus: true,
        child: Scaffold(
          key: const ValueKey('image-viewer'),
          backgroundColor: Colors.black.withValues(alpha: 1 - away * 0.9),
          body: Stack(
            children: [
              Positioned.fill(child: swipeable),
              if (chrome > 0) ...[
                Positioned(
                  left: 0,
                  right: 0,
                  top: 0,
                  child: Opacity(opacity: chrome, child: bar),
                ),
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
            ],
          ),
        ),
      ),
    );
  }
}

/// One picture, zoomable: the picture file at [path].
class _ZoomableImage extends StatefulWidget {
  const _ZoomableImage({
    super.key,
    required this.path,
    required this.label,
    required this.onZoomChanged,
    required this.onClose,
    this.heroTag,
    this.unreadableItem,
    this.onMenu,
  });

  final String path;

  /// The picture's name, for screen readers.
  final String label;
  final ValueChanged<bool> onZoomChanged;

  /// A single tap while not zoomed in.
  final VoidCallback onClose;

  /// [pictureHeroTag] of a picture opened from the timeline; none
  /// otherwise.
  final Object? heroTag;

  /// The timeline entry, when the picture is one: an unreadable picture
  /// then offers the system's viewer.
  final FileItem? unreadableItem;

  /// Right-click or long-press, at this global position; none: no menu.
  final ValueChanged<Offset>? onMenu;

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

  late final String _path = widget.path;

  /// Whether the picture may be decoded here; null while that is checked
  /// (only for a picture whose thumbnail was never shown).
  late bool? _safe = knownSafeToDecode(_path);

  ImageProvider? _thumb;
  ImageProvider? _full;

  /// What [_thumb] and [_full] were made for: device pixel ratio and
  /// [_fullSide].
  (double, int)? _madeFor;
  final List<(ImageStream, ImageStreamListener)> _streams = [];
  bool _resolving = false;

  /// The picture's width and height, from whichever of the two images is
  /// decoded first: the box the picture is laid out in has exactly its
  /// shape, which is what lets it grow out of a cropped thumbnail.
  Size? _shape;
  bool _failed = false;

  @override
  void initState() {
    super.initState();
    _transform.addListener(_reportZoom);
    _animation.addListener(() {
      final animation = _zoomAnimation;
      if (animation != null) _transform.value = animation.value;
    });
    if (_safe == null) {
      safeToDecode(_path).then((safe) {
        if (!mounted) return;
        setState(() => _safe = safe);
        if (safe) _resolve();
      });
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_safe == true) _resolve();
  }

  /// Asks for both images. A thumbnail already shown on the timeline is in
  /// Flutter's image cache, so its size arrives right here, before the
  /// first frame.
  void _resolve() {
    final view = MediaQuery.of(context);
    final madeFor = (view.devicePixelRatio, _fullSide(view));
    if (madeFor == _madeFor) return;
    _madeFor = madeFor;
    _unlisten();
    final thumb = _thumb = thumbnailImage(_path, madeFor.$1);
    final full = _full = _fullImage(_path, madeFor.$2);
    final configuration = createLocalImageConfiguration(context);
    _resolving = true;
    _listen(thumb.resolve(configuration), ImageStreamListener(_onImage));
    _listen(
      full.resolve(configuration),
      ImageStreamListener(
        _onImage,
        onError: (_, _) {
          if (mounted) setState(() => _failed = true);
        },
      ),
    );
    _resolving = false;
  }

  void _listen(ImageStream stream, ImageStreamListener listener) {
    stream.addListener(listener);
    _streams.add((stream, listener));
  }

  void _onImage(ImageInfo info, bool _) {
    final shape = Size(
      info.image.width.toDouble(),
      info.image.height.toDouble(),
    );
    info.dispose();
    if (_shape != null) return;
    if (_resolving) {
      _shape = shape;
    } else if (mounted) {
      setState(() => _shape = shape);
    }
  }

  void _unlisten() {
    for (final (stream, listener) in _streams) {
      stream.removeListener(listener);
    }
    _streams.clear();
  }

  @override
  void dispose() {
    _unlisten();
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

  /// The thumbnail's image under the sharp one; the sharp one shows once
  /// decoded. [fit] is [BoxFit.cover] inside a box of the picture's own
  /// shape (so nothing is cut), [BoxFit.contain] while the shape is not
  /// known yet.
  Widget _picture(BoxFit fit) => Stack(
    fit: StackFit.expand,
    children: [
      Image(
        image: _thumb!,
        fit: fit,
        filterQuality: FilterQuality.medium,
        gaplessPlayback: true,
        errorBuilder: (_, _, _) => const SizedBox.shrink(),
      ),
      Image(
        image: _full!,
        fit: fit,
        filterQuality: FilterQuality.medium,
        gaplessPlayback: true,
        semanticLabel: widget.label,
        frameBuilder: (context, child, frame, synchronous) =>
            frame == null && !synchronous ? const SizedBox.shrink() : child,
        errorBuilder: (_, _, _) => const SizedBox.shrink(),
      ),
    ],
  );

  @override
  Widget build(BuildContext context) {
    final Widget content;
    if (_safe == false || _failed) {
      content = _Unreadable(item: widget.unreadableItem);
    } else if (_safe == null || _thumb == null) {
      content = const SizedBox.expand();
    } else {
      content = LayoutBuilder(
        builder: (context, box) {
          final shape = _shape;
          if (shape == null) {
            return _hero(SizedBox.expand(child: _picture(BoxFit.contain)));
          }
          final fitted = applyBoxFit(BoxFit.contain, shape, box.biggest);
          return Center(
            child: SizedBox.fromSize(
              size: fitted.destination,
              child: _hero(_picture(BoxFit.cover)),
            ),
          );
        },
      );
    }
    // A single tap waits out the double-tap window first, so a double tap
    // only zooms and never closes. Drags (panning, swiping to the next
    // picture) and pinches are not taps.
    final menu = widget.onMenu;
    return GestureDetector(
      key: const ValueKey('image-viewer-picture'),
      onTap: () {
        if (!_zoomed && !_animation.isAnimating) widget.onClose();
      },
      onDoubleTapDown: (details) => _doubleTap = details,
      onDoubleTap: _toggleZoom,
      onSecondaryTapUp: menu == null
          ? null
          : (details) => menu(details.globalPosition),
      onLongPressStart: menu == null
          ? null
          : (details) {
              if (AppScope.platformOf(context).isAndroid) {
                HapticFeedback.vibrate();
              } else {
                HapticFeedback.mediumImpact();
              }
              menu(details.globalPosition);
            },
      child: InteractiveViewer(
        transformationController: _transform,
        minScale: 1,
        maxScale: 8,
        child: content,
      ),
    );
  }

  /// The viewer's side of [pictureHeroTag]. The flight always shows this
  /// side's images (sharp if decoded), in both directions.
  Widget _hero(Widget child) {
    final tag = widget.heroTag;
    if (tag == null) return child;
    return Hero(
      tag: tag,
      flightShuttleBuilder: (_, _, direction, from, to) =>
          ((direction == HeroFlightDirection.push ? to : from).widget as Hero)
              .child,
      child: child,
    );
  }
}

/// A picture Flutter cannot decode (an unusual format, or damaged). One on
/// the timeline ([item]) can still go to the system's viewer.
class _Unreadable extends StatelessWidget {
  const _Unreadable({required this.item});

  final FileItem? item;

  @override
  Widget build(BuildContext context) {
    final l = L10n.of(context);
    final item = this.item;
    final file = item == null ? null : openableFile(item);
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
            if (item != null && file != null) ...[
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

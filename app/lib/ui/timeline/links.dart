import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';

import '../../l10n/gen/l10n.dart';
import '../../platform/app_log.dart';
import '../../platform/platform_services.dart';
import '../../theme/theme.dart';
import '../scope.dart';

/// A web address in a text: the part of the text it takes, `[start, end)`,
/// and the address a tap opens.
class TextLink {
  const TextLink(this.start, this.end, this.url);

  final int start;
  final int end;
  final String url;

  @override
  bool operator ==(Object other) =>
      other is TextLink &&
      other.start == start &&
      other.end == end &&
      other.url == url;

  @override
  int get hashCode => Object.hash(start, end, url);

  @override
  String toString() => 'TextLink($start, $end, $url)';
}

/// `http://`, `https://` or `www.`, then everything up to the first space,
/// quote, angle bracket or character outside ASCII (an address is usually
/// followed directly by text in languages written without spaces).
/// `web/src/links.ts` finds the same addresses.
final _candidate = RegExp(
  r'(?:https?://|www\.)[^\x00-\x20\x7f-￿<>"`]+',
  caseSensitive: false,
);

/// A candidate right after one of these is part of a longer word or of
/// another kind of address (`ftp://www.…`, `name@www.…`).
final _joined = RegExp(r'[A-Za-z0-9/@._-]');

/// Punctuation that ends the sentence an address is in, not the address.
const _trailing = '.,;:!?\'*~';
const _closers = {')': '(', ']': '[', '}': '{'};

/// The web addresses in [text], in order: what starts with `http://`,
/// `https://` or `www.` (opened as `https`), without the punctuation after
/// it. A closing bracket stays only when the address opened it.
List<TextLink> findLinks(String text) {
  final links = <TextLink>[];
  for (final match in _candidate.allMatches(text)) {
    final start = match.start;
    if (start > 0 && _joined.hasMatch(text[start - 1])) continue;
    var end = match.end;
    while (end > start) {
      final last = text[end - 1];
      final opener = _closers[last];
      final extra =
          _trailing.contains(last) ||
          (opener != null &&
              _count(text, last, start, end) >
                  _count(text, opener, start, end));
      if (!extra) break;
      end--;
    }
    final shown = text.substring(start, end);
    final url = shown.toLowerCase().startsWith('www.')
        ? 'https://$shown'
        : shown;
    if (isWebUrl(url)) links.add(TextLink(start, end, url));
  }
  return links;
}

int _count(String text, String char, int start, int end) {
  var n = 0;
  for (var i = start; i < end; i++) {
    if (text[i] == char) n++;
  }
  return n;
}

/// Selectable text in which web addresses ([findLinks]) are underlined
/// and open on a tap or click ([PlatformServices.openLink]). Selecting,
/// also across an address, works as in any [SelectableText].
class LinkedText extends StatefulWidget {
  const LinkedText(
    this.text, {
    super.key,
    required this.style,
    this.contextMenuBuilder,
  });

  final String text;
  final TextStyle style;

  /// Null: the system's menu for selected text.
  final EditableTextContextMenuBuilder? contextMenuBuilder;

  @override
  State<LinkedText> createState() => _LinkedTextState();
}

class _LinkedTextState extends State<LinkedText> {
  List<TextLink> _links = const [];
  List<TapGestureRecognizer> _taps = const [];

  @override
  void initState() {
    super.initState();
    _find();
  }

  @override
  void didUpdateWidget(LinkedText old) {
    super.didUpdateWidget(old);
    if (old.text != widget.text) {
      _release();
      _find();
    }
  }

  @override
  void dispose() {
    _release();
    super.dispose();
  }

  void _find() {
    _links = findLinks(widget.text);
    _taps = [
      for (final link in _links)
        TapGestureRecognizer()..onTap = () => _open(link.url),
    ];
  }

  void _release() {
    for (final tap in _taps) {
      tap.dispose();
    }
  }

  Future<void> _open(String url) async {
    try {
      await AppScope.platformOf(context).openLink(url);
    } catch (e) {
      // No browser, or the system refused the address.
      AppLog.warn('link not opened: $e');
      if (!mounted) return;
      ScaffoldMessenger.maybeOf(context)
        ?..hideCurrentSnackBar()
        ..showSnackBar(SnackBar(content: Text(L10n.of(context).errGeneric)));
    }
  }

  @override
  Widget build(BuildContext context) {
    final text = widget.text;
    final linkStyle = TextStyle(
      decoration: TextDecoration.underline,
      decorationColor: context.fb.inkSoft,
    );
    final spans = <InlineSpan>[];
    var at = 0;
    for (var i = 0; i < _links.length; i++) {
      final link = _links[i];
      if (link.start > at) {
        spans.add(TextSpan(text: text.substring(at, link.start)));
      }
      spans.add(
        TextSpan(
          text: text.substring(link.start, link.end),
          style: linkStyle,
          recognizer: _taps[i],
          mouseCursor: SystemMouseCursors.click,
        ),
      );
      at = link.end;
    }
    if (at < text.length) spans.add(TextSpan(text: text.substring(at)));
    final span = TextSpan(children: spans);
    final menu = widget.contextMenuBuilder;
    return menu == null
        ? SelectableText.rich(span, style: widget.style)
        : SelectableText.rich(
            span,
            style: widget.style,
            contextMenuBuilder: menu,
          );
  }
}

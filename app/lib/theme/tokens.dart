import 'package:material_ui/material_ui.dart';

import '../backend/models.dart';

/// FerryBeam's colour tokens.
///
/// The rule behind the palette: hue is reserved for *state*. Everything
/// structural is ink on fog; green, amber, blue and grey only ever mean
/// direct, relay, Bluetooth and offline (and the progress of bytes
/// travelling on that path). The one exception is FerryBeam Plus, which has
/// its own mint.
/// That keeps the two things the user checks most often readable in a glance.
@immutable
class FbColors extends ThemeExtension<FbColors> {
  const FbColors({
    required this.fog,
    required this.paper,
    required this.raised,
    required this.ink,
    required this.inkSoft,
    required this.inkFaint,
    required this.line,
    required this.direct,
    required this.directSoft,
    required this.relay,
    required this.relaySoft,
    required this.bluetooth,
    required this.bluetoothSoft,
    required this.offline,
    required this.offlineSoft,
    required this.danger,
    required this.plus,
    required this.plusSoft,
  });

  /// Page background.
  final Color fog;

  /// Cards and bars that sit on the fog.
  final Color paper;

  /// Hover and pressed fills; also the track of progress bars.
  final Color raised;

  final Color ink;
  final Color inkSoft;
  final Color inkFaint;
  final Color line;

  final Color direct;
  final Color directSoft;
  final Color relay;
  final Color relaySoft;
  final Color bluetooth;
  final Color bluetoothSoft;
  final Color offline;
  final Color offlineSoft;
  final Color danger;

  /// FerryBeam Plus: icons and solid tiles, and the tint behind them.
  final Color plus;
  final Color plusSoft;

  static const light = FbColors(
    fog: Color(0xFFEEF1F4),
    paper: Color(0xFFFFFFFF),
    raised: Color(0xFFE3E8ED),
    ink: Color(0xFF17202A),
    inkSoft: Color(0xFF56616E),
    inkFaint: Color(0xFF8893A0),
    line: Color(0xFFD6DCE3),
    direct: Color(0xFF0A7F62),
    directSoft: Color(0xFFDDF3EC),
    relay: Color(0xFFA35F00),
    relaySoft: Color(0xFFFBEBD0),
    bluetooth: Color(0xFF1F5FBF),
    bluetoothSoft: Color(0xFFDCE8FA),
    offline: Color(0xFF7C8794),
    offlineSoft: Color(0xFFE4E8EC),
    danger: Color(0xFFB93A2B),
    plus: Color(0xFF0A7F62),
    plusSoft: Color(0xFFDDF3EC),
  );

  static const dark = FbColors(
    fog: Color(0xFF0E141A),
    paper: Color(0xFF161E27),
    raised: Color(0xFF222D39),
    ink: Color(0xFFE7EDF3),
    inkSoft: Color(0xFFA3AFBC),
    inkFaint: Color(0xFF6F7B88),
    line: Color(0xFF2A3541),
    direct: Color(0xFF45D3A6),
    directSoft: Color(0xFF12382F),
    relay: Color(0xFFF0B24A),
    relaySoft: Color(0xFF3D2E10),
    bluetooth: Color(0xFF7FB2FF),
    bluetoothSoft: Color(0xFF14294A),
    offline: Color(0xFF7D8996),
    offlineSoft: Color(0xFF1F2933),
    danger: Color(0xFFFF8272),
    plus: Color(0xFF45D3A6),
    plusSoft: Color(0xFF12382F),
  );

  Color route(PeerConnection c) => switch (c) {
    PeerConnection.direct => direct,
    PeerConnection.relay => relay,
    PeerConnection.bluetooth => bluetooth,
    PeerConnection.offline => offline,
  };

  Color routeSoft(PeerConnection c) => switch (c) {
    PeerConnection.direct => directSoft,
    PeerConnection.relay => relaySoft,
    PeerConnection.bluetooth => bluetoothSoft,
    PeerConnection.offline => offlineSoft,
  };

  @override
  FbColors copyWith() => this;

  @override
  FbColors lerp(ThemeExtension<FbColors>? other, double t) {
    if (other is! FbColors) return this;
    Color l(Color a, Color b) => Color.lerp(a, b, t)!;
    return FbColors(
      fog: l(fog, other.fog),
      paper: l(paper, other.paper),
      raised: l(raised, other.raised),
      ink: l(ink, other.ink),
      inkSoft: l(inkSoft, other.inkSoft),
      inkFaint: l(inkFaint, other.inkFaint),
      line: l(line, other.line),
      direct: l(direct, other.direct),
      directSoft: l(directSoft, other.directSoft),
      relay: l(relay, other.relay),
      relaySoft: l(relaySoft, other.relaySoft),
      bluetooth: l(bluetooth, other.bluetooth),
      bluetoothSoft: l(bluetoothSoft, other.bluetoothSoft),
      offline: l(offline, other.offline),
      offlineSoft: l(offlineSoft, other.offlineSoft),
      danger: l(danger, other.danger),
      plus: l(plus, other.plus),
      plusSoft: l(plusSoft, other.plusSoft),
    );
  }
}

extension FbTheme on BuildContext {
  FbColors get fb => Theme.of(this).extension<FbColors>()!;
  TextTheme get text => Theme.of(this).textTheme;
}

/// Type.
///
/// Atkinson Hyperlegible Next was drawn so that look-alike characters
/// (0/O, 1/l/I, 5/S) cannot be confused. This app asks people to compare
/// device IDs and read pairing codes by eye, so that property is the reason
/// for the choice, not decoration. The mono cut is used only for those
/// strings. CJK text is drawn with the first installed face of [fallback]:
/// the Simplified Chinese UI faces, preceded by the Japanese ones when the
/// app is shown in Japanese and by the Traditional Chinese ones when it is
/// shown in Traditional Chinese (a Simplified Chinese face would draw kana,
/// kanji and Traditional characters with Simplified Chinese glyph shapes).
abstract final class FbType {
  static const family = 'Atkinson Hyperlegible Next';
  static const mono = 'Atkinson Hyperlegible Mono';

  static const _chinese = <String>[
    'Microsoft YaHei UI',
    'PingFang SC',
    'Noto Sans CJK SC',
    'Noto Sans SC',
  ];
  static const _japanese = <String>[
    'Yu Gothic UI',
    'Meiryo UI',
    'Hiragino Sans',
    'Noto Sans CJK JP',
    'Noto Sans JP',
  ];
  static const _traditionalChinese = <String>[
    'Microsoft JhengHei UI',
    'PingFang TC',
    'Noto Sans CJK TC',
    'Noto Sans TC',
  ];

  /// The fallback faces for an app shown in [language], as `shownLanguage`
  /// (`l10n/language.dart`) names it.
  static List<String> fallbackFor(String language) => switch (language) {
    'ja' => const [..._japanese, ..._chinese],
    'zh-hant' => const [..._traditionalChinese, ..._chinese],
    _ => _chinese,
  };

  /// The fallback faces of the language on screen. Set by the app's root
  /// (`app.dart`) before it builds the theme and the pages.
  static List<String> fallback = _chinese;

  static TextStyle style(
    double size, {
    int weight = 400,
    double? height,
    double spacing = 0,
    Color? color,
  }) => TextStyle(
    fontFamily: family,
    fontFamilyFallback: fallback,
    fontSize: size,
    height: height,
    letterSpacing: spacing,
    color: color,
    fontWeight: _weight(weight),
    // The bundled file is a variable font; set the axis explicitly so the
    // weight is exact on every platform.
    fontVariations: [FontVariation.weight(weight.toDouble())],
  );

  static TextStyle monoStyle(double size, {int weight = 400, Color? color}) =>
      TextStyle(
        fontFamily: mono,
        fontFamilyFallback: fallback,
        fontSize: size,
        height: 1.35,
        color: color,
        fontWeight: _weight(weight),
        fontVariations: [FontVariation.weight(weight.toDouble())],
        fontFeatures: const [FontFeature.tabularFigures()],
      );

  static FontWeight _weight(int w) => switch (w) {
    <= 350 => FontWeight.w300,
    <= 450 => FontWeight.w400,
    <= 550 => FontWeight.w500,
    <= 650 => FontWeight.w600,
    _ => FontWeight.w700,
  };

  /// A 1.2 scale from a 14 px body: 12 · 14 · 17 · 20 · 24.
  static TextTheme textTheme(Color ink, Color soft) => TextTheme(
    headlineSmall: style(
      24,
      weight: 650,
      height: 1.2,
      spacing: -0.2,
      color: ink,
    ),
    titleLarge: style(20, weight: 650, height: 1.25, spacing: -0.1, color: ink),
    titleMedium: style(17, weight: 600, height: 1.3, color: ink),
    titleSmall: style(14, weight: 600, height: 1.35, color: ink),
    bodyLarge: style(16, height: 1.5, color: ink),
    bodyMedium: style(14, height: 1.45, color: ink),
    bodySmall: style(12.5, height: 1.4, color: soft),
    labelLarge: style(14, weight: 600, height: 1.2, color: ink),
    labelMedium: style(12.5, weight: 600, height: 1.2, color: ink),
    labelSmall: style(11.5, weight: 500, height: 1.2, color: soft),
  );
}

/// Spacing and shape. Radii differ by role: small for controls, medium for
/// timeline entries, large for sheets and dialogs.
abstract final class FbShape {
  static const double control = 8;
  static const double entry = 12;
  static const double sheet = 20;

  /// Width at which the app switches from the phone layout to the desktop
  /// layout (side rail, two-column timeline).
  static const double wideBreakpoint = 760;
}

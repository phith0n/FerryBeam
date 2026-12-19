import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import 'tokens.dart';

export 'tokens.dart';

/// The hand pointer over anything clickable, on every platform.
///
/// Flutter's own default (`WidgetStateMouseCursor.adaptiveClickable`) is
/// the plain arrow on Windows, macOS and Linux and the hand only on the web;
/// people expect the hand. Buttons, menus, list rows and switches get it
/// from the theme below; [InkWell]s have no theme for it and pass this
/// themselves.
const WidgetStateMouseCursor fbClickCursor = WidgetStateMouseCursor.clickable;

ThemeData buildTheme(Brightness brightness) {
  final c = brightness == Brightness.light ? FbColors.light : FbColors.dark;
  final text = FbType.textTheme(c.ink, c.inkSoft);

  final scheme = ColorScheme(
    brightness: brightness,
    primary: c.ink,
    onPrimary: c.paper,
    secondary: c.inkSoft,
    onSecondary: c.paper,
    error: c.danger,
    onError: c.paper,
    surface: c.paper,
    onSurface: c.ink,
    onSurfaceVariant: c.inkSoft,
    outline: c.line,
    outlineVariant: c.line,
    surfaceContainerLowest: c.paper,
    surfaceContainerLow: c.paper,
    surfaceContainer: c.paper,
    surfaceContainerHigh: c.raised,
    surfaceContainerHighest: c.raised,
    surfaceTint: Colors.transparent,
    inverseSurface: c.ink,
    onInverseSurface: c.paper,
    shadow: const Color(0x33000000),
  );

  final controlShape = RoundedRectangleBorder(
    borderRadius: BorderRadius.circular(FbShape.control),
  );
  const buttonPadding = EdgeInsets.symmetric(horizontal: 16, vertical: 12);

  OutlineInputBorder inputBorder(Color color, [double width = 1]) =>
      OutlineInputBorder(
        borderRadius: BorderRadius.circular(FbShape.control),
        borderSide: BorderSide(color: color, width: width),
      );

  return ThemeData(
    useMaterial3: true,
    brightness: brightness,
    colorScheme: scheme,
    extensions: [c],
    scaffoldBackgroundColor: c.fog,
    canvasColor: c.fog,
    textTheme: text,
    fontFamily: FbType.family,
    fontFamilyFallback: FbType.fallback,
    splashFactory: InkSparkle.splashFactory,
    visualDensity: VisualDensity.standard,
    dividerTheme: DividerThemeData(color: c.line, thickness: 1, space: 1),
    iconTheme: IconThemeData(color: c.inkSoft, size: 20),
    appBarTheme: AppBarTheme(
      backgroundColor: c.fog,
      foregroundColor: c.ink,
      elevation: 0,
      scrolledUnderElevation: 0,
      centerTitle: false,
      titleTextStyle: text.titleLarge,
      systemOverlayStyle: brightness == Brightness.light
          ? SystemUiOverlayStyle.dark
          : SystemUiOverlayStyle.light,
    ),
    filledButtonTheme: FilledButtonThemeData(
      style: FilledButton.styleFrom(
        backgroundColor: c.ink,
        foregroundColor: c.paper,
        disabledBackgroundColor: c.raised,
        disabledForegroundColor: c.inkFaint,
        textStyle: text.labelLarge,
        padding: buttonPadding,
        minimumSize: const Size(0, 40),
        shape: controlShape,
        enabledMouseCursor: SystemMouseCursors.click,
      ),
    ),
    outlinedButtonTheme: OutlinedButtonThemeData(
      style: OutlinedButton.styleFrom(
        foregroundColor: c.ink,
        side: BorderSide(color: c.line),
        textStyle: text.labelLarge,
        padding: buttonPadding,
        minimumSize: const Size(0, 40),
        shape: controlShape,
        enabledMouseCursor: SystemMouseCursors.click,
      ),
    ),
    textButtonTheme: TextButtonThemeData(
      style: TextButton.styleFrom(
        foregroundColor: c.ink,
        textStyle: text.labelLarge,
        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
        minimumSize: const Size(0, 36),
        shape: controlShape,
        enabledMouseCursor: SystemMouseCursors.click,
      ),
    ),
    iconButtonTheme: IconButtonThemeData(
      style: IconButton.styleFrom(
        foregroundColor: c.inkSoft,
        shape: controlShape,
        enabledMouseCursor: SystemMouseCursors.click,
      ),
    ),
    inputDecorationTheme: InputDecorationThemeData(
      filled: true,
      fillColor: c.paper,
      isDense: true,
      contentPadding: const EdgeInsets.symmetric(horizontal: 12, vertical: 12),
      hintStyle: text.bodyMedium!.copyWith(color: c.inkFaint),
      border: inputBorder(c.line),
      enabledBorder: inputBorder(c.line),
      focusedBorder: inputBorder(c.ink, 1.5),
      errorBorder: inputBorder(c.danger),
      focusedErrorBorder: inputBorder(c.danger, 1.5),
    ),
    dialogTheme: DialogThemeData(
      backgroundColor: c.paper,
      elevation: 8,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(FbShape.sheet),
      ),
      titleTextStyle: text.titleLarge,
      contentTextStyle: text.bodyMedium,
    ),
    bottomSheetTheme: BottomSheetThemeData(
      backgroundColor: c.paper,
      elevation: 8,
      showDragHandle: true,
      dragHandleColor: c.line,
      shape: const RoundedRectangleBorder(
        borderRadius: BorderRadius.vertical(
          top: Radius.circular(FbShape.sheet),
        ),
      ),
    ),
    snackBarTheme: SnackBarThemeData(
      behavior: SnackBarBehavior.floating,
      backgroundColor: c.ink,
      contentTextStyle: text.bodyMedium!.copyWith(color: c.paper),
      actionTextColor: c.paper,
      shape: controlShape,
      width: 420,
    ),
    popupMenuTheme: PopupMenuThemeData(
      color: c.paper,
      elevation: 6,
      textStyle: text.bodyMedium,
      shape: RoundedRectangleBorder(
        borderRadius: BorderRadius.circular(FbShape.entry),
        side: BorderSide(color: c.line),
      ),
      mouseCursor: fbClickCursor,
    ),
    listTileTheme: const ListTileThemeData(mouseCursor: fbClickCursor),
    tooltipTheme: TooltipThemeData(
      waitDuration: const Duration(milliseconds: 500),
      decoration: BoxDecoration(
        color: c.ink,
        borderRadius: BorderRadius.circular(6),
      ),
      textStyle: text.labelSmall!.copyWith(color: c.paper),
    ),
    navigationBarTheme: NavigationBarThemeData(
      backgroundColor: c.paper,
      elevation: 0,
      height: 64,
      indicatorColor: c.raised,
      labelTextStyle: WidgetStateProperty.resolveWith(
        (states) => text.labelSmall!.copyWith(
          color: states.contains(WidgetState.selected) ? c.ink : c.inkSoft,
          fontWeight: states.contains(WidgetState.selected)
              ? FontWeight.w600
              : FontWeight.w500,
        ),
      ),
      iconTheme: WidgetStateProperty.resolveWith(
        (states) => IconThemeData(
          size: 22,
          color: states.contains(WidgetState.selected) ? c.ink : c.inkSoft,
        ),
      ),
    ),
    switchTheme: SwitchThemeData(
      mouseCursor: fbClickCursor,
      thumbColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? c.paper : c.inkFaint,
      ),
      trackColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? c.ink : c.raised,
      ),
      trackOutlineColor: WidgetStateProperty.resolveWith(
        (s) => s.contains(WidgetState.selected) ? c.ink : c.line,
      ),
    ),
    progressIndicatorTheme: ProgressIndicatorThemeData(
      color: c.ink,
      linearTrackColor: c.raised,
      circularTrackColor: c.raised,
    ),
    textSelectionTheme: TextSelectionThemeData(
      cursorColor: c.ink,
      selectionColor: c.ink.withValues(alpha: 0.18),
      selectionHandleColor: c.ink,
    ),
    focusColor: c.ink.withValues(alpha: 0.08),
    hoverColor: c.ink.withValues(alpha: 0.04),
    highlightColor: c.ink.withValues(alpha: 0.06),
  );
}

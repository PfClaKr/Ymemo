/// The app's two themes, and the one screen family that keeps the light one regardless.
///
/// The screens around the notes — the list, settings, pairing, the lock screen — follow the
/// phone's dark mode. A note does not: its editor and its history are drawn on the note's own
/// paper (see `palette.dart`), which is light by what it is, so they are always set in the
/// light theme ([PaperTheme]) and their text, caret and underlines stay dark on it.
library;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

/// The app's accent, the gold of the icon.
const _seed = Color(0xFFE6D24A);

/// Status bar icons that read on a background of [brightness]. Transparent, because the app
/// draws edge to edge; set through every AppBar, and globally for screens without one.
SystemUiOverlayStyle overlayFor(Brightness brightness) => SystemUiOverlayStyle(
      statusBarColor: Colors.transparent,
      statusBarIconBrightness:
          brightness == Brightness.dark ? Brightness.light : Brightness.dark,
      statusBarBrightness: brightness,
    );

ThemeData ymemoTheme(Brightness brightness) {
  final scheme = ColorScheme.fromSeed(seedColor: _seed, brightness: brightness);
  return ThemeData(
      colorScheme: scheme,
      useMaterial3: true,
      fontFamily: 'Pretendard',
      // Rounded, filled fields with no outline — the search box and the dialogs' inputs —
      // rather than Material's default boxed underline.
      //
      // An *underline* border with no line and round corners, not an outline one: a filled
      // field with an outline floats its label onto the outline, and with the outline gone the
      // label sat across the top edge of the box, half out of it and against the text above.
      // The underline shape keeps a floating label inside the fill.
      inputDecorationTheme: InputDecorationTheme(
        filled: true,
        border: UnderlineInputBorder(
          borderRadius: BorderRadius.circular(14),
          borderSide: BorderSide.none,
        ),
      ),
      appBarTheme: AppBarTheme(
        systemOverlayStyle: overlayFor(brightness),
        // No change of colour when the list scrolls under the bar. Material 3 swaps the bar
        // to a darker container colour (and a tint) the moment content passes beneath it,
        // which read as the header turning a different colour halfway down the memos. The
        // background is pinned to the page's own, in both states.
        backgroundColor: scheme.surface,
        scrolledUnderElevation: 0,
        surfaceTintColor: Colors.transparent,
      ),
      // A screen's main button in the app's gold, as the desktop's `PrimaryButton` is. The
      // seed's own primary is a dark olive, which made "Create" and "First memo" a different
      // colour from the + beside them.
      filledButtonTheme: FilledButtonThemeData(
        style: FilledButton.styleFrom(
          backgroundColor: const Color(0xFFE2C22A),
          foregroundColor: const Color(0xFF3A3208),
          // The whole style: it stands in for the theme's, so what is left out here comes
          // from the system, its font included.
          textStyle: const TextStyle(
              fontFamily: 'Pretendard', fontSize: 14, height: 1.43, fontWeight: FontWeight.w700),
        ),
      ),
      // The + in the app's gold, in both modes. Material's primary container is a dim olive in
      // the dark and a pale cream in the light, which made the one button that starts a memo
      // a different colour from "first memo" right above it and from the desktop's +.
      // Switches too, as the desktop's are.
      switchTheme: SwitchThemeData(
        trackColor: WidgetStateProperty.resolveWith((states) =>
            states.contains(WidgetState.selected) && !states.contains(WidgetState.disabled)
                ? const Color(0xFFE2C22A)
                : null),
        thumbColor: WidgetStateProperty.resolveWith((states) =>
            states.contains(WidgetState.selected) && !states.contains(WidgetState.disabled)
                ? const Color(0xFF3A3208)
                : null),
      ),
      // Round corners on what opens over the page, like the cards and sheets under it.
      popupMenuTheme: PopupMenuThemeData(
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
      ),
      snackBarTheme: SnackBarThemeData(
        behavior: SnackBarBehavior.floating,
        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
      ),
      floatingActionButtonTheme: const FloatingActionButtonThemeData(
        backgroundColor: Color(0xFFE2C22A),
        foregroundColor: Color(0xFF3A3208),
      ),
    );
}

/// A note's own screens: always the light theme, whatever the phone is set to.
///
/// Sheets and dialogs opened from inside inherit it too — `showModalBottomSheet` and
/// `showDialog` capture the theme of the context they are called from.
class PaperTheme extends StatelessWidget {
  const PaperTheme({super.key, required this.builder});

  final WidgetBuilder builder;

  @override
  Widget build(BuildContext context) =>
      Theme(data: ymemoTheme(Brightness.light), child: Builder(builder: builder));
}

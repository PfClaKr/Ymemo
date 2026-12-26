/// Small layout helpers shared by the screens.
library;

import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/material.dart';

import 'errors.dart';
import 'host.dart' as host;
import 'src/rust/api.dart' show FfiStrings;

/// Height of the system navigation bar (or gesture pill) at the bottom of the screen.
///
/// Scrollables add it to their padding rather than being wrapped in a `SafeArea`: the
/// content still scrolls *under* the translucent bar, which is the point of edge to edge,
/// but the last row can be scrolled clear of it instead of ending up underneath.
double bottomInset(BuildContext context) => MediaQuery.paddingOf(context).bottom;

/// A page's padding: clear of the gesture bar, and of the camera or the navigation bar at the
/// side of a phone held sideways. Past [width] the rest is margin, so a tablet's fields and
/// lines do not run from one edge to the other.
EdgeInsets pagePadding(BuildContext context,
    {double side = 16, double top = 0, double bottom = 16, double width = 640}) {
  final bars = MediaQuery.paddingOf(context);
  final spare = (MediaQuery.sizeOf(context).width - bars.horizontal - width) / 2;
  final margin = math.max(side, spare);
  return EdgeInsets.fromLTRB(
      bars.left + margin, top, bars.right + margin, bars.bottom + bottom);
}

/// [text] with Korean words kept whole at the end of a line. Broken between any two syllables,
/// as text is laid out by default, a sentence ended with "니다." alone on the next line.
String keepWords(String text) =>
    text.replaceAllMapped(RegExp(r'(?<=\S)[가-힣]'), (m) => '\u2060${m[0]}');

/// A sentence or more of the app's own words, read out as written and wrapped by the word.
class Prose extends StatelessWidget {
  const Prose(this.text, {super.key, this.style, this.textAlign});

  final String text;
  final TextStyle? style;
  final TextAlign? textAlign;

  @override
  Widget build(BuildContext context) => Text(keepWords(text),
      style: style, textAlign: textAlign, semanticsLabel: text);
}

/// Says what went wrong, in the core's own words.
void showError(BuildContext context, Object error) => ScaffoldMessenger.of(context)
    .showSnackBar(SnackBar(content: Text(errorMessage(error))));

/// Offers to take back what was just done, for a few seconds. `persist` has to be said: a bar
/// with a button stays up for good otherwise, over the list and over every later message.
void showUndo(ScaffoldMessengerState messenger, String said, FfiStrings strings,
    VoidCallback onUndo) {
  messenger.hideCurrentSnackBar();
  messenger.showSnackBar(SnackBar(
    content: Text(said),
    duration: const Duration(seconds: 6),
    persist: false,
    action: SnackBarAction(label: strings.undo, onPressed: onUndo),
  ));
}

/// Asks before something a stray tap should not be enough for. True only when [confirm] was
/// pressed; backing out or tapping outside is a no.
Future<bool> confirmAction(
  BuildContext context, {
  required String message,
  required String confirm,
  required String cancel,
}) async {
  final answer = await showDialog<bool>(
    context: context,
    builder: (context) => AlertDialog(
      content: Prose(message),
      actions: [
        TextButton(onPressed: () => Navigator.pop(context, false), child: Text(cancel)),
        FilledButton(onPressed: () => Navigator.pop(context, true), child: Text(confirm)),
      ],
    ),
  );
  return answer ?? false;
}

/// A short menu from the bottom edge. It takes the height it needs and scrolls past that: a
/// plain sheet stops at 9/16 of the screen, which on a phone held sideways cut "delete" off.
Future<T?> showMenuSheet<T>(BuildContext context, WidgetBuilder builder) => showModalBottomSheet<T>(
      context: context,
      isScrollControlled: true,
      useSafeArea: true,
      builder: (context) =>
          SafeArea(child: SingleChildScrollView(child: Builder(builder: builder))),
    );

/// Whether [bytes] are a HEIC or AVIF picture, by the box every such file opens with.
bool isHeif(Uint8List bytes) =>
    bytes.length > 12 && String.fromCharCodes(bytes, 4, 8) == 'ftyp';

/// A picture as it goes into the vault: untouched, except that HEIC and AVIF become JPEG.
/// Phones take photos in them, and on the desktop such a photo was only ever "missing".
Future<({Uint8List bytes, String name, String mime})> sharedPicture(
    Uint8List bytes, String name, String mime) async {
  final jpeg = isHeif(bytes) ? await host.toJpeg(bytes) : null;
  if (jpeg == null) return (bytes: bytes, name: name, mime: mime);
  final dot = name.lastIndexOf('.');
  return (
    bytes: jpeg,
    name: '${dot > 0 ? name.substring(0, dot) : name}.jpg',
    mime: 'image/jpeg',
  );
}

/// A picture's pixel size, or null when it will not decode; the core then assumes 1:1.
Future<ui.Size?> decodeImageSize(Uint8List bytes) async {
  try {
    final codec = await ui.instantiateImageCodec(bytes);
    final frame = await codec.getNextFrame();
    final size = ui.Size(frame.image.width.toDouble(), frame.image.height.toDouble());
    frame.image.dispose();
    codec.dispose();
    return size;
  } catch (_) {
    return null;
  }
}

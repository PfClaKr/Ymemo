/// Opening what a memo leads to by tapping it, over a field that is not being written in.
library;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter/rendering.dart' show RenderEditable;

import '../links.dart';

/// Lies over the field [field] and takes only the taps that land on a link; the rest, and
/// every drag, are the field's.
class LinkTaps extends StatelessWidget {
  const LinkTaps({super.key, required this.field, required this.linksOf, required this.onLink});

  final GlobalKey field;

  /// The links in the field right now.
  final List<Link> Function() linksOf;
  final void Function(Target target) onLink;

  Target? _at(Offset global) {
    RenderEditable? found;
    void visit(RenderObject o) {
      if (o is RenderEditable) {
        found = o;
      } else if (found == null) {
        o.visitChildren(visit);
      }
    }

    final root = field.currentContext?.findRenderObject();
    if (root == null) return null;
    visit(root);
    final writing = found;
    if (writing == null) return null;
    final offset = writing.getPositionForPoint(global).offset;
    final local = writing.globalToLocal(global);
    for (final l in linksOf()) {
      if (offset < l.start || offset > l.end) continue;
      // Beside the end of the line it is on is not on it.
      final boxes =
          writing.getBoxesForSelection(TextSelection(baseOffset: l.start, extentOffset: l.end));
      if (boxes.any((b) => b.toRect().inflate(3).contains(local))) return l.target;
    }
    return null;
  }

  @override
  Widget build(BuildContext context) => RawGestureDetector(
        behavior: HitTestBehavior.translucent,
        gestures: {
          _LinkTap: GestureRecognizerFactoryWithHandlers<_LinkTap>(_LinkTap.new, (tap) {
            tap
              ..at = _at
              ..follow = onLink;
          }),
        },
      );
}

class _LinkTap extends TapGestureRecognizer {
  Target? Function(Offset global)? at;
  void Function(Target target)? follow;

  @override
  bool isPointerAllowed(PointerDownEvent event) {
    final target = at?.call(event.position);
    if (target == null) return false;
    onTap = () => follow?.call(target);
    return super.isPointerAllowed(event);
  }
}

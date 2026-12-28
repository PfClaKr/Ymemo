/// The past versions of a memo or folder, and putting one back.
library;

import 'dart:async';

import 'package:flutter/material.dart';

import '../errors.dart';
import '../markdown_style.dart';
import '../palette.dart';
import '../src/rust/api.dart';
import '../memo_title.dart';
import '../theme.dart';
import '../ui_util.dart';

/// Every past version of one memo, and the way back to any of them.
///
/// The desktop has had this since the history landed; the phone had the same versions sitting
/// in the same logs and no screen that could reach them — which mattered most in exactly the
/// case the undo bar does not cover, a memo edited into uselessness rather than deleted.
///
/// Restoring is not a rewrite: it appends the old values as a new edit, so the versions it
/// stepped over stay readable and two devices restoring at once merge instead of fighting.
/// See `Vault::restore`.
class HistoryScreen extends StatefulWidget {
  const HistoryScreen({
    super.key,
    required this.strings,
    required this.memoId,
    required this.title,
    required this.color,
    this.markdown = false,
  });

  final FfiStrings strings;
  final String memoId;
  final String title;
  final String color;

  /// Whether the whole memo is markdown, now: its versions are drawn as it is.
  final bool markdown;

  @override
  State<HistoryScreen> createState() => _HistoryScreenState();
}

class _HistoryScreenState extends State<HistoryScreen> {
  List<FfiRevision> _revisions = [];
  bool _loading = true;
  int? _selected;

  /// Whether anything was restored, so the screen behind knows to reload.
  bool _changed = false;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    try {
      final revisions = await memoHistory(id: widget.memoId);
      // Closed, each row saying what it changed: the newest is what the memo already says,
      // and open it pushed the versions somebody came for off the screen. A lone one opens.
      if (mounted) {
        setState(() {
          _revisions = revisions;
          _loading = false;
          _selected ??= revisions.length == 1 ? 0 : null;
        });
      }
    } catch (e) {
      if (!mounted) return;
      setState(() => _loading = false);
      _say(errorMessage(e));
    }
  }

  void _say(String message) => ScaffoldMessenger.of(context)
      .showSnackBar(SnackBar(content: Text(message), duration: const Duration(seconds: 2)));

  Future<void> _restore(FfiRevision revision) async {
    try {
      await memoRestore(id: widget.memoId, index: revision.index);
      _changed = true;
      // Nothing stays open afterwards: `_selected` is an index into a list that has just
      // grown a row at the top, so the expanded row would be the revision below the one it
      // was showing.
      if (mounted) setState(() => _selected = null);
      await _load();
      if (mounted) _say(widget.strings.historyRestored);
    } catch (e) {
      if (mounted) _say(errorMessage(e));
    }
  }

  String _when(int millis) => revisionTime(millis, widget.strings);

  @override
  Widget build(BuildContext context) => PaperTheme(builder: _page);

  Widget _page(BuildContext context) {
    final ink = paletteInk(widget.color);
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) Navigator.of(context).pop(_changed);
      },
      child: Scaffold(
        backgroundColor: paletteBg(widget.color),
        // The paper, as in the editor: the bar and the cards were the note's strong bar
        // colour, a screen of saturated yellow that did not look like the note it belongs to.
        appBar: AppBar(
          title: Text(widget.title.isEmpty ? widget.strings.newMemo : widget.title),
          backgroundColor: paletteBg(widget.color),
          surfaceTintColor: Colors.transparent,
          scrolledUnderElevation: 0,
          foregroundColor: ink,
        ),
        body: _loading
            ? const Center(child: CircularProgressIndicator())
            : _revisions.isEmpty
                ? Center(child: Text(widget.strings.historyEmpty))
                : ListView.builder(
                    padding: pagePadding(context, side: 12, top: 12, bottom: 12),
                    itemCount: _revisions.length,
                    itemBuilder: (context, i) {
                      final revision = _revisions[i];
                      final open = _selected == i;
                      // Newest first, so the top row is what the memo already holds: putting
                      // it back would change nothing and only add a row. Marked, not offered.
                      final current = i == 0;
                      return Card(
                        margin: const EdgeInsets.only(bottom: 8),
                        elevation: 0,
                        color: Colors.white.withValues(alpha: open ? 0.75 : 0.5),
                        shape: RoundedRectangleBorder(
                          borderRadius: BorderRadius.circular(14),
                          side: BorderSide(color: ink.withValues(alpha: open ? 0.3 : 0.12)),
                        ),
                        clipBehavior: Clip.antiAlias,
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          children: [
                            ListTile(
                              title: Text(_when(revision.at),
                                  style: TextStyle(fontWeight: FontWeight.bold, color: ink)),
                              subtitle: Text(
                                [
                                  revision.kind,
                                  if (current) widget.strings.historyCurrent,
                                  revision.device,
                                  revision.changed,
                                ]
                                    .where((part) => part.isNotEmpty)
                                    .join(' · '),
                                maxLines: 2,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(color: ink.withValues(alpha: 0.75)),
                              ),
                              // Tapping opens the version in place. A phone has no room for
                              // the desktop's second pane, and pushing a page to read two
                              // lines of a memo is a page too many.
                              onTap: () => setState(() => _selected = open ? null : i),
                              trailing: Icon(open ? Icons.expand_less : Icons.expand_more,
                                  color: ink),
                            ),
                            if (open) ...[
                              Divider(height: 1, color: ink.withValues(alpha: 0.12)),
                              // Its title too, unless the writing opens with it: a version
                              // that changed only the title looked like the one before it.
                              if (revision.body.isNotEmpty &&
                                  revision.title.trim().isNotEmpty &&
                                  revision.title.trim() != firstLine(revision.body, markdown: widget.markdown).trim())
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(16, 12, 16, 0),
                                  child: Text(
                                    revision.title,
                                    style: Theme.of(context)
                                        .textTheme
                                        .titleMedium
                                        ?.copyWith(fontWeight: FontWeight.w700, color: ink),
                                  ),
                                ),
                              Padding(
                                padding: const EdgeInsets.fromLTRB(16, 12, 16, 4),
                                child: _VersionText(
                                  text: revision.body.isEmpty ? revision.title : revision.body,
                                  ink: ink,
                                  markdown: widget.markdown,
                                ),
                              ),
                              // A deletion is a revision with nothing in it; the version
                              // before it is the one to go back to. At the right end, where
                              // the main button sits everywhere else in the app.
                              if (revision.restorable && !current)
                                Padding(
                                  padding: const EdgeInsets.fromLTRB(16, 4, 16, 12),
                                  child: Align(
                                    alignment: Alignment.centerRight,
                                    child: FilledButton(
                                      onPressed: () => _restore(revision),
                                      child: Text(widget.strings.historyRestore),
                                    ),
                                  ),
                                )
                              else
                                const SizedBox(height: 8),
                            ],
                          ],
                        ),
                      );
                    },
                  ),
      ),
    );
  }
}

/// One version's writing, drawn the way the editor draws it — the markdown regions styled and
/// the code coloured on a block of its own — and still selectable, so a passage can be copied
/// out without putting the whole version back. It used to be the raw string: every fence and
/// asterisk, which looked like no note anybody had written.
class _VersionText extends StatelessWidget {
  const _VersionText({required this.text, required this.ink, required this.markdown});

  final String text;
  final bool markdown;
  final Color ink;

  @override
  Widget build(BuildContext context) {
    // The editor's body style in the ink this screen is written in.
    final base = (Theme.of(context).textTheme.bodyLarge ?? const TextStyle(fontSize: 16))
        .copyWith(color: ink);
    final codeBackground = ink.withValues(alpha: 0.10);
    final span = TextSpan(
      style: base,
      children: markdownSpans(
        text,
        base: base,
        marker: ink.withValues(alpha: 0.45),
        codeBackground: codeBackground,
        blockBackground: false,
        markdown: markdown,
      ),
    );
    return Stack(
      // The block reaches a little past the words into the card's padding, so code does not
      // sit flush against its own background's edge.
      clipBehavior: Clip.none,
      children: [
        Positioned.fill(
          child: CustomPaint(
            painter: CodeBlockPainter(
              source: text,
              text: span,
              textScaler: MediaQuery.textScalerOf(context),
              color: codeBackground,
              line: ink.withValues(alpha: 0.45),
              markdown: markdown,
              inset: 6,
            ),
          ),
        ),
        SelectableText.rich(span),
      ],
    );
  }
}

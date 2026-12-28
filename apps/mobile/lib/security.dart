// The master password and the recovery code.
//
// Both operations rewrite `vault.json`'s key wrapper and nothing else — no memo is
// re-encrypted, no log or blob is rewritten, no other device is touched — so they finish in
// the time of a couple of Argon2id runs and there is nothing here to show progress for. The
// core is where that is explained (`ymemo_core::vault`).
//
// The one thing this screen is careful about is the code itself: `vaultIssueRecoveryCode`
// returns it once and stores only its wrapper, so a code that scrolls off the screen
// unwritten is gone for good. That is why issuing pushes a page the user has to acknowledge
// rather than dropping a snackbar.

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import 'errors.dart';
import 'src/rust/api.dart';
import 'ui_util.dart';

/// Change the password, and issue or reissue the recovery code.
class SecurityScreen extends StatefulWidget {
  const SecurityScreen({super.key, required this.strings, required this.vaultDir});

  final FfiStrings strings;

  /// Read directly to answer "does this vault have a recovery code", which is a fact about
  /// `vault.json` rather than about the open vault.
  final String vaultDir;

  @override
  State<SecurityScreen> createState() => _SecurityScreenState();
}

class _SecurityScreenState extends State<SecurityScreen> {
  final _current = TextEditingController();
  final _next = TextEditingController();
  final _confirm = TextEditingController();

  bool _hasRecovery = false;
  bool _busy = false;
  bool _reveal = false;

  /// Shortest new password accepted, from the core; 8 until it has answered.
  int _minPassword = 8;
  String? _error;

  @override
  void initState() {
    super.initState();
    _refreshRecovery();
    passwordMinChars().then((min) {
      if (mounted) setState(() => _minPassword = min);
    }, onError: (_) {});
    // The button follows the fields, as on the desktop: pressing it over empty ones only
    // produced an error about a password nobody had typed yet.
    for (final c in [_current, _next, _confirm]) {
      c.addListener(_fieldsChanged);
    }
  }

  void _fieldsChanged() => setState(() {});

  bool get _tooShort => _next.text.characters.length < _minPassword;

  bool get _canChange =>
      _current.text.isNotEmpty && !_tooShort && _confirm.text == _next.text;

  /// What still stands in the way of the new password, said while it is typed as on the lock
  /// screen: a rule until the second field is reached, a mistake from there on.
  Widget? _newPasswordNote() {
    final s = widget.strings;
    final colors = Theme.of(context).colorScheme;
    final repeated = _confirm.text.isNotEmpty;
    if (_next.text.isNotEmpty && _tooShort) {
      return _note(s.passwordTooShort, repeated ? colors.error : colors.onSurfaceVariant);
    }
    if (repeated && _confirm.text != _next.text) return _note(s.passwordMismatch, colors.error);
    return null;
  }

  Widget _note(String text, Color color) => Padding(
        padding: const EdgeInsets.only(top: 8),
        child: Prose(text, style: TextStyle(color: color)),
      );

  @override
  void dispose() {
    _current.dispose();
    _next.dispose();
    _confirm.dispose();
    super.dispose();
  }

  Future<void> _refreshRecovery() async {
    final has = await vaultHasRecoveryCode(vaultDir: widget.vaultDir);
    if (mounted) setState(() => _hasRecovery = has);
  }

  Future<void> _changePassword() async {
    final s = widget.strings;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await vaultChangePassword(current: _current.text, newPassword: _next.text);
      _current.clear();
      _next.clear();
      _confirm.clear();
      if (!mounted) return;
      // The stored session key is the *data* key, which a password change does not move, so
      // staying unlocked here is correct rather than an oversight.
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(s.passwordChanged)));
    } catch (e) {
      // Core errors already arrive in the current language.
      if (mounted) setState(() => _error = errorMessage(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _issueRecovery() async {
    // A new code kills the one already written down, so with one on record it asks first.
    if (_hasRecovery) {
      final s = widget.strings;
      final sure = await confirmAction(
        context,
        message: s.reissueWarning,
        confirm: s.reissueRecovery,
        cancel: s.cancel,
      );
      if (!sure || !mounted) return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final code = await vaultIssueRecoveryCode();
      if (!mounted) return;
      await showRecoveryCode(context, widget.strings, code);
      await _refreshRecovery();
    } catch (e) {
      if (mounted) setState(() => _error = errorMessage(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.strings;
    return Scaffold(
      appBar: AppBar(title: Text(s.securitySection)),
      body: ListView(
        padding: pagePadding(context, top: 8),
        children: [
          _header(s.changePassword),
          Prose(s.passwordHint, style: Theme.of(context).textTheme.bodySmall),
          const SizedBox(height: 12),
          TextField(
            controller: _current,
            obscureText: true,
            decoration: InputDecoration(labelText: s.currentPassword),
            textInputAction: TextInputAction.next,
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _next,
            obscureText: !_reveal,
            autocorrect: false,
            enableSuggestions: false,
            decoration: InputDecoration(
              labelText: s.newPassword,
              suffixIcon: ExcludeFocus(
                child: IconButton(
                  icon: Icon(_reveal ? Icons.visibility_off : Icons.visibility),
                  tooltip: _reveal ? s.hidePassword : s.showPassword,
                  onPressed: () => setState(() => _reveal = !_reveal),
                ),
              ),
            ),
            textInputAction: TextInputAction.next,
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _confirm,
            obscureText: !_reveal,
            autocorrect: false,
            enableSuggestions: false,
            decoration: InputDecoration(labelText: s.confirmPassword),
            onSubmitted: (_) => _busy || !_canChange ? null : _changePassword(),
          ),
          if (_newPasswordNote() case final note?) note,
          if (_error != null) _note(_error!, Theme.of(context).colorScheme.error),
          const SizedBox(height: 12),
          FilledButton(
            onPressed: _busy || !_canChange ? null : _changePassword,
            child: Text(s.changePassword),
          ),

          const Divider(height: 40),
          _header(s.recoveryCode),
          Text(
            _hasRecovery ? s.recoveryPresent : s.recoveryAbsent,
            style: Theme.of(context).textTheme.bodyMedium,
          ),
          const SizedBox(height: 4),
          Prose(s.recoveryHint, style: Theme.of(context).textTheme.bodySmall),
          const SizedBox(height: 12),
          OutlinedButton.icon(
            onPressed: _busy ? null : _issueRecovery,
            icon: const Icon(Icons.vpn_key_outlined),
            label: Text(_hasRecovery ? s.reissueRecovery : s.issueRecovery),
          ),
        ],
      ),
    );
  }

  Widget _header(String text) => Padding(
        padding: const EdgeInsets.only(top: 8, bottom: 8),
        child: Text(
          text,
          style: Theme.of(context)
              .textTheme
              .titleMedium
              ?.copyWith(color: Theme.of(context).colorScheme.primary),
        ),
      );
}

/// Copies `text` and says so on itself: the bar that said it lay over the page's only way out,
/// and took the tap meant for it.
class _CopyButton extends StatefulWidget {
  const _CopyButton({required this.strings, required this.text});

  final FfiStrings strings;
  final String text;

  @override
  State<_CopyButton> createState() => _CopyButtonState();
}

class _CopyButtonState extends State<_CopyButton> {
  bool _copied = false;

  @override
  Widget build(BuildContext context) => OutlinedButton.icon(
        onPressed: () async {
          await Clipboard.setData(ClipboardData(text: widget.text));
          if (mounted) setState(() => _copied = true);
        },
        icon: Icon(_copied ? Icons.check : Icons.copy),
        label: Text(_copied ? widget.strings.copied : widget.strings.copy),
      );
}

/// A recovery code four groups to a line; `recovery_lines` on the desktop.
String recoveryLines(String code) {
  final groups = code.split('-');
  return [
    for (var i = 0; i < groups.length; i += 4)
      groups.sublist(i, i + 4 > groups.length ? groups.length : i + 4).join('-'),
  ].join('\n');
}

/// Done when the recovery code on screen has been acknowledged; null while there is none.
/// Whoever takes the app's pages down waits for it: the code is on that page and nowhere else.
Future<void>? recoveryCodeOnScreen;

/// Shows a freshly issued recovery code and does not leave until it is acknowledged.
///
/// A full page rather than a snackbar or a dismissible dialog, because this is the **only**
/// time the code exists in readable form: `barrierDismissible: false` and no back button, so
/// it cannot be swiped away by accident with nothing written down.
Future<void> showRecoveryCode(BuildContext context, FfiStrings strings, String code) {
  // Both ways here come straight from a password field, and its keyboard stayed up over a
  // page with nothing to type into — covering half of it, on the one page that has to be read.
  FocusManager.instance.primaryFocus?.unfocus();
  final shown = Navigator.of(context).push<void>(MaterialPageRoute(
    fullscreenDialog: true,
    builder: (context) => PopScope(
      canPop: false,
      child: Scaffold(
        appBar: AppBar(title: Text(strings.recoveryCode), automaticallyImplyLeading: false),
        // Scrolls where it does not fit — a phone held sideways, large text. The button is the
        // only way off this page, and below the edge of the screen it was no way at all.
        body: CustomScrollView(
          slivers: [
            SliverFillRemaining(
              hasScrollBody: false,
              child: Padding(
                padding: pagePadding(context, side: 24, top: 24, bottom: 24),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.stretch,
                  children: [
                    Prose(strings.recoveryWarning,
                        style: Theme.of(context).textTheme.bodyMedium),
                    const SizedBox(height: 20),
                    DecoratedBox(
                      decoration: BoxDecoration(
                        color: Theme.of(context).colorScheme.surfaceContainerHighest,
                        borderRadius: BorderRadius.circular(14),
                      ),
                      child: Padding(
                        padding: const EdgeInsets.symmetric(vertical: 16, horizontal: 8),
                        child: SelectableText(
                          // Four groups to a line, as on the desktop, so it breaks between groups.
                          // Whitespace is ignored when a code is read back.
                          recoveryLines(code),
                          textAlign: TextAlign.center,
                          // Spaced, to keep the characters apart when copying by hand.
                          style: const TextStyle(
                            fontFamily: 'monospace',
                            fontSize: 20,
                            letterSpacing: 2,
                          ),
                        ),
                      ),
                    ),
                    const SizedBox(height: 20),
                    _CopyButton(strings: strings, text: code),
                    const Spacer(),
                    FilledButton(
                      onPressed: () => Navigator.of(context).pop(),
                      child: Text(strings.recoveryAck),
                    ),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    ),
  ));
  return recoveryCodeOnScreen = shown.whenComplete(() => recoveryCodeOnScreen = null);
}

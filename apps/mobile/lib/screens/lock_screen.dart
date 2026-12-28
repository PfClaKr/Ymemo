/// The lock screen: unlocking, creating a vault, linking a new device, and the ways back
/// from a forgotten password.
library;

import 'dart:async';

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../errors.dart';
import '../security.dart';
import '../settings.dart';
import '../src/rust/api.dart';
import '../sync.dart';
import '../ui_util.dart';
import 'sync_screen.dart';

/// Lock screen: opens the vault with the master password, creating it if needed.
///
/// Pairing is reachable from here, before any password: a device that has just been installed
/// has to receive the existing vault.json before it can be unlocked at all.
class LockScreen extends StatefulWidget {
  const LockScreen({
    super.key,
    required this.strings,
    required this.sync,
    required this.settings,
    required this.cacheDbPath,
    required this.onUnlocked,
  });

  final FfiStrings strings;
  final SyncController sync;

  /// Read for one thing only: whether biometric unlock was turned on.
  final SettingsStore settings;

  final String cacheDbPath;

  /// Called once the vault is open; the app decides what to show next.
  final Future<void> Function() onUnlocked;

  @override
  State<LockScreen> createState() => _LockScreenState();
}

class _LockScreenState extends State<LockScreen> {
  /// How often `vault.json` is re-read while this screen is up. Cheap — two `exists` checks
  /// — and it has to be a poll: the daemon delivers a paired device's vault whenever it
  /// likes, with no user action to hang the update on.
  static const _probeInterval = Duration(seconds: 3);

  final _password = TextEditingController();
  final _passwordFocus = FocusNode();
  /// Typed again when a vault is being created. This is the one password in the app that is
  /// never checked against anything before it is used: a slip encrypts every memo under a
  /// password nobody knows, and the recovery code that would rescue it is only issued on the
  /// screen *after* this one. Changing the password already asks twice; creating it did not
  /// — and on a phone, where every character is a tap on glass and shows as a dot.
  final _confirm = TextEditingController();
  /// Whether the password fields are showing their text. The desktop's field has this built
  /// in; here it is a button, off by default.
  bool _reveal = false;

  /// Recovery inputs, only built while the forgotten-password panel is open.
  final _recoveryCode = TextEditingController();
  final _recoveryPassword = TextEditingController();
  final _recoveryConfirm = TextEditingController();

  String? _error;

  /// A plain message rather than a failure — only "everything was deleted, create a new
  /// vault" so far. Kept apart from [_error] because red would make a completed reset read
  /// as a failed one.
  String? _notice;

  bool _busy = false;

  /// Whether `vault.json` is already there. It decides the whole screen: entering a password
  /// versus setting one, and whether there is anything to recover in the first place.
  bool _vaultExists = false;
  bool _hasRecovery = false;

  /// Whether `vault.json` has been asked about at all. Until it has, [_vaultExists] is only
  /// a default, and drawing from it put the first-run choice up for a moment on every start —
  /// "how do you want to start?" flashing past on the way to a password prompt.
  bool _probed = false;

  /// Whether the forgotten-password panel is open, and whether the wipe inside it has been
  /// confirmed once — deleting every memo on the device is not a single tap.
  bool _recovering = false;
  bool _confirmingReset = false;

  /// Whether the first-run screen is still on the choice rather than the password field.
  /// Only ever true while there is no vault; pairing one in flips `_vaultExists` and the
  /// screen becomes the unlock prompt on its own.
  bool _choosing = true;

  /// Whether to draw the fingerprint button: the setting is on, a key is stored, and the
  /// device can actually check one. Resolved once, asynchronously, because all three
  /// questions cross the platform channel.
  bool _biometricReady = false;

  /// So a refused or cancelled prompt is not immediately put up again by a rebuild. The
  /// button stays, and pressing it asks again.
  bool _biometricTried = false;

  Timer? _probe;

  @override
  void initState() {
    super.initState();
    _probeVault();
    _probe = Timer.periodic(_probeInterval, (_) => _probeVault());
    _prepareBiometrics();
    passwordMinChars().then((n) {
      if (mounted) setState(() => _minPassword = n);
    });
  }

  /// Decides whether the fingerprint button belongs on this screen, and offers the prompt
  /// straight away if it does — reaching for a finger is why the setting was turned on, and
  /// making it a two-step (open the app, press a button, then the prompt) would undo that.
  Future<void> _prepareBiometrics() async {
    if (!widget.settings.value.biometricUnlock) return;
    const store = BiometricStore();
    final ready = await store.enrolled && await store.available;
    if (!mounted || !ready) return;
    setState(() => _biometricReady = true);
    await _unlockWithBiometrics();
  }

  /// Opens the vault with the key the fingerprint releases.
  ///
  /// A refusal is silent: the user either cancelled, or their finger was not recognised and
  /// the system prompt has already said so. A key that does **not** open the vault leaves it
  /// to the password, which replaces the key. It is not deleted here: a full disk fails the
  /// same way, and the switch would have gone on saying it was on with nothing behind it.
  Future<void> _unlockWithBiometrics() async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _biometricTried = true;
      _error = null;
      _notice = null;
    });
    try {
      final key = await const BiometricStore().unlock(
        widget.strings.biometricUnlock,
        title: widget.strings.biometricPrompt,
        cancel: widget.strings.cancel,
      );
      if (key == null) {
        // Refused, or the keystore no longer gives the key up and it was dropped.
        if (!await const BiometricStore().enrolled) {
          await widget.settings.biometricOff();
          if (mounted) setState(() => _biometricReady = false);
        }
        return;
      }
      await vaultOpenWithKey(
        vaultDir: widget.sync.paths.vaultDir,
        cacheDbPath: widget.cacheDbPath,
        key: Uint8List.fromList(key),
      );
      await widget.onUnlocked();
    } catch (e) {
      debugPrint('the stored fingerprint key did not open the vault: $e');
      if (mounted) {
        setState(() {
          _biometricReady = false;
          _error = errorMessage(e);
        });
      }
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  @override
  void dispose() {
    _probe?.cancel();
    _password.dispose();
    _passwordFocus.dispose();
    _confirm.dispose();
    _recoveryCode.dispose();
    _recoveryPassword.dispose();
    _recoveryConfirm.dispose();
    super.dispose();
  }

  /// Reads what `vault.json` says, without unlocking anything.
  ///
  /// Pairing runs from this very screen, and a fresh install receives the existing vault
  /// while the screen sits there — so this is what turns "set a password" into "enter the
  /// password" the moment the vault lands, instead of inviting the user to create a second
  /// one with a different salt that could never converge with the first.
  Future<void> _probeVault() async {
    final dir = widget.sync.paths.vaultDir;
    final exists = await vaultExists(vaultDir: dir);
    final hasRecovery = await vaultHasRecoveryCode(vaultDir: dir);
    // Only on a real change: a rebuild every three seconds would be pure waste, and it would
    // land in the middle of typing.
    if (!mounted || (_probed && exists == _vaultExists && hasRecovery == _hasRecovery)) return;
    setState(() {
      _probed = true;
      _vaultExists = exists;
      _hasRecovery = hasRecovery;
    });
  }

  /// Whether the button may be pressed: a password, and — when creating — the same one twice.
  bool get _canSubmit =>
      _password.text.isNotEmpty &&
      (_vaultExists || (!_tooShort(_password.text) && _confirm.text == _password.text));

  /// Shortest new password accepted, from the core; 8 until it has answered.
  int _minPassword = 8;

  /// Only a *new* password is held to it: a vault made with a shorter one still opens.
  bool _tooShort(String password) => password.characters.length < _minPassword;

  Future<void> _unlock() async {
    if (!_canSubmit || _busy) return;
    setState(() {
      _busy = true;
      _error = null;
      _notice = null;
    });
    try {
      // A device that has never had a vault is creating one here; `vaultOpen` does both, and
      // this is the only moment that can be told apart afterwards.
      final creating = !await vaultExists(vaultDir: widget.sync.paths.vaultDir);
      // The same directory the daemon shares (see main), so what arrives is what is opened.
      await vaultOpen(
        vaultDir: widget.sync.paths.vaultDir,
        cacheDbPath: widget.cacheDbPath,
        password: _password.text,
      );
      if (creating) {
        // A vault created right after a reset needs the shared folder back; the daemon is
        // already running by then, so nothing else would put it there.
        try {
          await widget.sync.ensureFolder();
        } catch (e) {
          debugPrint('could not register the shared folder: $e');
        }
        await _showFreshRecoveryCode();
      }
      await widget.onUnlocked();
    } catch (e) {
      // Core errors already arrive in the current language. The password is selected and the
      // keyboard, which its own button put away, is back: a retry is typed straight over it.
      if (!mounted) return;
      setState(() => _error = errorMessage(e));
      _passwordFocus.requestFocus();
      _password.selection = TextSelection(baseOffset: 0, extentOffset: _password.text.length);
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Issues the new vault's recovery code and shows it before the memo list ever appears.
  ///
  /// A vault whose password is lost on the day it was created is the case this exists for, so
  /// the code is put in front of the user at the one moment they are certainly paying
  /// attention. A vault without a code still works, so a failure here is reported and stepped
  /// over rather than blocking the app somebody just set up.
  Future<void> _showFreshRecoveryCode() async {
    try {
      final code = await vaultIssueRecoveryCode();
      if (!mounted) return;
      await showRecoveryCode(context, widget.strings, code);
    } catch (e) {
      debugPrint('could not issue a recovery code: $e');
    }
  }

  /// As on the desktop: pressed over empty fields the button did nothing and said nothing.
  bool get _canRecover =>
      _recoveryCode.text.isNotEmpty &&
      !_tooShort(_recoveryPassword.text) &&
      _recoveryPassword.text == _recoveryConfirm.text;

  /// Sets a new password from the recovery code, then unlocks with it.
  ///
  /// Only the header is rewritten, so a wrong code costs one Argon2id run and leaves the
  /// vault exactly as it was.
  Future<void> _recover() async {
    if (!_canRecover || _busy) return;
    setState(() {
      _busy = true;
      _error = null;
      _notice = null;
    });
    try {
      await vaultResetPasswordWithRecovery(
        vaultDir: widget.sync.paths.vaultDir,
        code: _recoveryCode.text,
        newPassword: _recoveryPassword.text,
      );
      await vaultOpen(
        vaultDir: widget.sync.paths.vaultDir,
        cacheDbPath: widget.cacheDbPath,
        password: _recoveryPassword.text,
      );
      _leaveRecovery();
      await widget.onUnlocked();
    } catch (e) {
      if (mounted) setState(() => _error = errorMessage(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Deletes this device's vault and cache: the last way out of a forgotten password.
  ///
  /// The unsharing that has to come first is the core's job (`vaultReset`), not this
  /// screen's — syncthing propagates deletions, and wiping a folder it still carries would
  /// take the other devices' memos with it. Both stored keys go too: they are the data key
  /// of a vault that no longer exists.
  Future<void> _reset() async {
    setState(() {
      _busy = true;
      _error = null;
      _notice = null;
    });
    try {
      await vaultReset(
        vaultDir: widget.sync.paths.vaultDir,
        cacheDbPath: widget.cacheDbPath,
      );
      await const SessionStore().forget();
      await const BiometricStore().forget();
      if (widget.settings.value.biometricUnlock) await widget.settings.biometricOff();
      if (mounted) setState(() => _biometricReady = false);
      _leaveRecovery();
      _password.clear(); // the one that did not open it, or it stood in the new vault's field
      // Empty and shared with nobody, for the "link to another device" that may come next.
      try {
        await widget.sync.ensureFolder();
      } catch (e) {
        debugPrint('could not register the shared folder: $e');
      }
      await _probeVault();
      if (mounted) setState(() => _notice = widget.strings.resetDone);
    } catch (e) {
      if (mounted) setState(() => _error = errorMessage(e));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  /// Closes the panel and empties it; a recovery code must not be left in a field, nor what
  /// was wrong with one under the password.
  void _leaveRecovery() {
    _recoveryCode.clear();
    _recoveryPassword.clear();
    _recoveryConfirm.clear();
    if (mounted) {
      setState(() {
        _recovering = false;
        _confirmingReset = false;
        _error = null;
      });
    }
  }

  /// Whether the screen is on a panel that has somewhere to go back to: the recovery form,
  /// or setting a password after choosing to start fresh.
  bool get _inSubPanel => _recovering || (!_vaultExists && !_choosing);

  /// Back to the screen this panel was opened from, by the button or the system's back.
  void _backOut() {
    if (_recovering) {
      _leaveRecovery();
    } else if (!_vaultExists && !_choosing) {
      _password.clear();
      _confirm.clear();
      setState(() {
        _choosing = true;
        _error = null;
      });
    }
  }

  @override
  Widget build(BuildContext context) {
    final s = widget.strings;
    // The system's back steps out of a panel rather than out of the app: this is the root
    // route, and back on it closed Ymemo from the middle of setting a password.
    return PopScope(
      canPop: !_inSubPanel,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop && !_busy) _backOut();
      },
      child: Scaffold(
        appBar: AppBar(
          // No title: the lock screen says what it is. The action is here so a fresh install
          // can pair before it has a vault to unlock.
          backgroundColor: Colors.transparent,
          actions: [SyncButton(strings: s, sync: widget.sync)],
        ),
        body: Center(
          // Scrollable, because the recovery panel plus a keyboard is taller than a phone.
          child: SingleChildScrollView(
            padding: pagePadding(context, side: 24, top: 24, bottom: 24, width: 400),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              children: !_probed
                  // Only the mark until it is known which screen this is.
                  ? const [_Wordmark(locked: false)]
                  : _recovering
                      ? _recoveryPanel(s)
                      : (!_vaultExists && _choosing)
                          ? _setupPanel(s)
                          : _passwordPanel(s),
            ),
          ),
        ),
      ),
    );
  }

  /// A message in the theme's error colour, under the field it is about.
  /// Not [wrong] is a rule while the password is being typed: red, it scolded the first letter.
  Widget _errorText(String text, {bool wrong = true}) {
    final colors = Theme.of(context).colorScheme;
    return Padding(
      padding: const EdgeInsets.only(top: 8),
      child: Prose(text, style: TextStyle(color: wrong ? colors.error : colors.onSurfaceVariant)),
    );
  }

  /// The first screen on a device with no vault: the two ways to start, each saying what
  /// pressing it will do.
  ///
  /// A card rather than a button, because the choice does not undo. Creating a vault on a
  /// device that should have been paired gives it a key of its own and the two never merge —
  /// so that warning belongs on the choice itself, not in a footnote under both.
  List<Widget> _setupPanel(FfiStrings s) => [
        _Wordmark(locked: _vaultExists),
        const SizedBox(height: 20),
        // After a reset, which ends on this panel: it said nothing about having worked.
        if (_notice != null)
          Padding(
            padding: const EdgeInsets.only(bottom: 16),
            child: Prose(_notice!, textAlign: TextAlign.center),
          ),
        Text(s.setupQuestion, style: Theme.of(context).textTheme.titleSmall),
        const SizedBox(height: 12),
        _SetupChoice(
          title: s.setupNewTitle,
          detail: s.setupNewDetail,
          onTap: () => setState(() => _choosing = false),
        ),
        const SizedBox(height: 10),
        _SetupChoice(
          title: s.setupLinkTitle,
          detail: s.setupLinkDetail,
          // Pairing lives behind the app bar's button on this very screen; sending the user
          // there is the whole point of the card.
          onTap: () => SyncButton.open(context, widget.strings, widget.sync),
        ),
      ];

  /// The normal way in: type the password, or set one on a device with no vault yet.
  List<Widget> _passwordPanel(FfiStrings s) => [
        _Wordmark(locked: _vaultExists),
        const SizedBox(height: 16),
        if (!_vaultExists)
          Padding(
            padding: const EdgeInsets.only(bottom: 12),
            child: Prose(
              s.newVaultHint,
              textAlign: TextAlign.center,
              style: Theme.of(context).textTheme.bodySmall,
            ),
          ),
        TextField(
          controller: _password,
          focusNode: _passwordFocus,
          obscureText: !_reveal,
          // The one thing to do here is type, so the keyboard comes up with the screen — unless
          // the fingerprint prompt is about to, which a keyboard would sit under.
          autofocus: !_vaultExists || !widget.settings.value.biometricUnlock,
          // Shown in the clear, a password is otherwise text the keyboard learns from and
          // offers back as a suggestion — measured: Gboard put it on its strip.
          autocorrect: false,
          enableSuggestions: false,
          decoration: InputDecoration(
            labelText: _vaultExists ? s.masterPassword : s.newPassword,
            // Out of the focus order, so the keyboard's "next" goes on to the confirmation
            // field rather than stopping on this button and putting the keyboard away.
            suffixIcon: ExcludeFocus(
              child: IconButton(
                icon: Icon(_reveal ? Icons.visibility_off : Icons.visibility),
                tooltip: _reveal ? s.hidePassword : s.showPassword,
                onPressed: () => setState(() => _reveal = !_reveal),
              ),
            ),
          ),
          textInputAction: _vaultExists ? TextInputAction.go : TextInputAction.next,
          onSubmitted: (_) => _unlock(),
          onChanged: (_) => setState(() {}),
        ),
        // Only when there is no vault yet: unlocking checks the password against the vault,
        // so a typo there costs one more try.
        if (!_vaultExists) ...[
          const SizedBox(height: 8),
          TextField(
            controller: _confirm,
            obscureText: !_reveal,
            autocorrect: false,
            enableSuggestions: false,
            decoration: InputDecoration(labelText: s.repeatPassword),
            onSubmitted: (_) => _unlock(),
            onChanged: (_) => setState(() {}),
          ),
          if (_password.text.isNotEmpty && _tooShort(_password.text))
            _errorText(s.passwordTooShort, wrong: _confirm.text.isNotEmpty)
          else if (_confirm.text.isNotEmpty && _confirm.text != _password.text)
            _errorText(s.repeatMismatch),
        ],
        if (_error != null) _errorText(_error!),
        if (_notice != null)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Prose(_notice!, textAlign: TextAlign.center),
          ),
        const SizedBox(height: 16),
        // As wide as the field above it and as tall as a thumb: the one thing to press on
        // this screen, which sat as a small pill in the middle under a full-width field.
        FilledButton(
          style: FilledButton.styleFrom(
            minimumSize: const Size.fromHeight(52),
            shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
          ),
          onPressed: _busy || !_canSubmit ? null : _unlock,
          child: Text(_busy
              ? s.opening
              : _vaultExists
                  ? s.unlock
                  : s.createVault),
        ),
        // Only once the prompt has been offered and dismissed: while it is still up, or on
        // the way to it, a second button for the same thing is just in the way.
        if (_biometricReady && _biometricTried)
          TextButton.icon(
            onPressed: _busy ? null : _unlockWithBiometrics,
            icon: const Icon(Icons.fingerprint),
            label: Text(s.biometricUnlock),
          ),
        // The way back to the two choices, which the desktop has as its "back" button. Without
        // it the only way out of a mistaken "start fresh" was to leave the app.
        if (!_vaultExists)
          TextButton(
            onPressed: _busy ? null : _backOut,
            child: Text(s.back),
          ),
        // Nothing to recover before a vault exists, and offering it would only confuse.
        if (_vaultExists)
          TextButton(
            onPressed: _busy
                ? null
                : () => setState(() {
                      _recovering = true;
                      _error = null;
                      _notice = null;
                    }),
            child: Text(s.forgotPassword),
          ),
      ];

  /// The forgotten-password panel: the recovery code, or starting over.
  List<Widget> _recoveryPanel(FfiStrings s) => [
        Text(s.forgotPassword, style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 16),
        if (_hasRecovery) ...[
          Prose(s.recoveryPrompt, style: Theme.of(context).textTheme.bodyMedium),
          const SizedBox(height: 12),
          TextField(
            controller: _recoveryCode,
            autofocus: true,
            autocorrect: false,
            enableSuggestions: false,
            decoration: InputDecoration(labelText: s.recoveryCode),
            textInputAction: TextInputAction.next,
            onChanged: (_) => setState(() {}),
          ),
          const SizedBox(height: 8),
          TextField(
            controller: _recoveryPassword,
            obscureText: true,
            decoration: InputDecoration(labelText: s.newPassword),
            textInputAction: TextInputAction.next,
            onChanged: (_) => setState(() {}),
          ),
          const SizedBox(height: 8),
          // Typed twice, for the same reason the first-run screen asks twice: this password
          // is never checked against anything before it is used, and the header it rewrites
          // is synced — so a slip hands every device a password nobody knows. The recovery
          // code still works afterwards, which is the only reason this is a nuisance rather
          // than a disaster.
          TextField(
            controller: _recoveryConfirm,
            obscureText: true,
            decoration: InputDecoration(labelText: s.repeatPassword),
            onSubmitted: (_) => _recover(),
            onChanged: (_) => setState(() {}),
          ),
          if (_recoveryPassword.text.isNotEmpty && _tooShort(_recoveryPassword.text))
            _errorText(s.passwordTooShort, wrong: _recoveryConfirm.text.isNotEmpty)
          else if (_recoveryConfirm.text.isNotEmpty &&
              _recoveryConfirm.text != _recoveryPassword.text)
            _errorText(s.repeatMismatch),
          const SizedBox(height: 12),
          FilledButton(
            style: FilledButton.styleFrom(
              minimumSize: const Size.fromHeight(52),
              shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
            ),
            onPressed: _busy || !_canRecover ? null : _recover,
            child: Text(s.resetPassword),
          ),
        ] else
          Prose(s.noRecovery, style: Theme.of(context).textTheme.bodyMedium),
        if (_error != null) _errorText(_error!),
        const Divider(height: 40),
        Prose(s.resetVaultHint, style: Theme.of(context).textTheme.bodySmall),
        const SizedBox(height: 12),
        // Two taps, and the second one says what it does. The first press only arms the
        // button; nothing is deleted until the confirmation is pressed — which is filled red,
        // as the desktop's is, so the armed state does not look like the one before it.
        if (!_confirmingReset)
          OutlinedButton(
            onPressed: _busy ? null : () => setState(() => _confirmingReset = true),
            style: OutlinedButton.styleFrom(
                foregroundColor: Theme.of(context).colorScheme.error),
            child: Text(s.resetVault),
          )
        else
          FilledButton(
            onPressed: _busy ? null : _reset,
            style: FilledButton.styleFrom(
              backgroundColor: Theme.of(context).colorScheme.error,
              foregroundColor: Theme.of(context).colorScheme.onError,
            ),
            child: Text(s.resetVaultConfirm),
          ),
        TextButton(
          onPressed: _busy ? null : _leaveRecovery,
          child: Text(s.cancel),
        ),
      ];
}

/// The app's name, with the padlock that says what it is for.
///
/// Material's bundled icon font, not a 🔒: an emoji is drawn by whatever the phone vendor
/// ships, and the desktop had to stop using them for the same reason.
class _Wordmark extends StatelessWidget {
  const _Wordmark({required this.locked});

  /// The padlock only once there is a vault to be locked: on a device setting up for the
  /// first time it said "locked" about nothing, the same thing the desktop's title said.
  final bool locked;

  /// The app's mark over its name: the first thing on the first screen, where a name in
  /// plain text looked like a placeholder for a logo that was never put in.
  @override
  Widget build(BuildContext context) => Column(
        children: [
          Image.asset('assets/logo.png', width: 88, height: 88),
          const SizedBox(height: 12),
          Row(
            mainAxisAlignment: MainAxisAlignment.center,
            children: [
              Text('Ymemo',
                  style: Theme.of(context)
                      .textTheme
                      .headlineSmall
                      ?.copyWith(fontWeight: FontWeight.w700)),
              if (locked) ...[
                const SizedBox(width: 8),
                Icon(Icons.lock_outline,
                    size: 20, color: Theme.of(context).colorScheme.onSurfaceVariant),
              ],
            ],
          ),
        ],
      );
}

/// One of the two ways to start on a fresh install: a heading and the sentence saying what
/// choosing it does. Mirrors `SetupChoice` in the desktop's theme.slint.
class _SetupChoice extends StatelessWidget {
  const _SetupChoice({required this.title, required this.detail, required this.onTap});

  final String title;
  final String detail;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Material(
      color: scheme.surfaceContainerHighest,
      borderRadius: BorderRadius.circular(12),
      child: InkWell(
        borderRadius: BorderRadius.circular(12),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.all(14),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(title, style: Theme.of(context).textTheme.titleMedium),
              const SizedBox(height: 6),
              Prose(detail, style: Theme.of(context).textTheme.bodySmall),
            ],
          ),
        ),
      ),
    );
  }
}

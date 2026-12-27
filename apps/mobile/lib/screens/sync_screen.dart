/// Linking devices: this one's code, pairing, the 6-digit LAN code and the devices the
/// vault is shared with.
library;

import 'dart:async';
import 'dart:ui' as ui;

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';

import '../errors.dart';
import '../src/rust/api.dart';
import '../sync.dart';
import '../ui_util.dart';
import 'scan_screen.dart';

/// App-bar button opening the sync screen, with the daemon's state on its face: a spinner
/// while it starts, a struck-through icon when there is nothing to sync with.
class SyncButton extends StatelessWidget {
  const SyncButton({super.key, required this.strings, required this.sync});

  final FfiStrings strings;
  final SyncController sync;

  @override
  Widget build(BuildContext context) {
    return ListenableBuilder(
      listenable: sync,
      builder: (context, _) {
        final Widget state;
        if (sync.starting) {
          state = const SizedBox(
            width: 18,
            height: 18,
            child: CircularProgressIndicator(strokeWidth: 2),
          );
        } else if (sync.running || sync.idle) {
          state = const Icon(Icons.devices);
        } else {
          state = const Icon(Icons.cloud_off);
        }
        // A request only reaches this device while the app is open, so it has to be visible
        // from the screen the user is already on rather than only inside the pairing screen.
        final icon = sync.pending.isEmpty
            ? state
            : Badge(label: Text('${sync.pending.length}'), child: state);
        return IconButton(
          icon: icon,
          tooltip: strings.syncDevices,
          onPressed: () => open(context, strings, sync),
        );
      },
    );
  }

  /// Opens the pairing screen. Shared with the first-run "connect to another device" card,
  /// so the two cannot drift into opening different things.
  static Future<void> open(
      BuildContext context, FfiStrings strings, SyncController sync) {
    return Navigator.of(context).push(
      MaterialPageRoute(builder: (_) => SyncScreen(strings: strings, sync: sync)),
    );
  }
}

/// Pairing and the list of paired devices.
///
/// Pairing is **mutual**: adding the other device here only opens this side. Hence the code
/// at the top — the other device has to be given it, by QR from the desktop's window or by
/// typing it in. Until both sides have done their half, syncthing never connects the two.
class SyncScreen extends StatefulWidget {
  const SyncScreen({super.key, required this.strings, required this.sync});

  final FfiStrings strings;
  final SyncController sync;

  @override
  State<SyncScreen> createState() => _SyncScreenState();
}

class _SyncScreenState extends State<SyncScreen> {
  /// How often the shown code is re-read and incoming pairings are collected. The code
  /// rotates once a minute; this is only so the screen never shows a stale one.
  static const _lanPollInterval = Duration(seconds: 1);

  /// How often the devices are read again: a link comes up some seconds after it is allowed,
  /// and the device we asked may have answered.
  static const _devicePollInterval = Duration(seconds: 2);

  /// Consecutive polls the peer must look connected before this is called a link.
  ///
  /// One is not enough: while the request is unanswered the peer's handshake completes and is
  /// *then* refused, so `connected` flickers true for a fraction of a second on every retry.
  /// Two polls two seconds apart never straddle that.
  static const _linkedPolls = 2;

  List<FfiSharedDevice> _devices = const [];

  final _lanInput = TextEditingController();
  /// The other device's pairing code, typed or pasted rather than scanned.
  final _peerInput = TextEditingController();
  bool _adding = false;
  String? _lanCode;
  String? _lanMessage;
  /// Why there is no code to show yet. Gone once there is one.
  String? _lanError;
  bool _joining = false;
  Timer? _lanPoll;
  bool _polling = false;

  /// The device this one scanned and is waiting to be allowed in by, with the eight
  /// characters its screen is showing. Null when nothing is outstanding.
  String? _waitingPeer;
  String? _waitingCode;
  int _connectedPolls = 0;
  Timer? _devicePoll;
  bool _readingDevices = false;

  @override
  void initState() {
    super.initState();
    // Not in the middle of a build: what listens to it would redraw.
    scheduleMicrotask(widget.sync.startForPairing);
    _reloadDevices();
    _devicePoll = Timer.periodic(_devicePollInterval, (_) => _pollDevices());
    _startLan();
  }

  @override
  void dispose() {
    _lanPoll?.cancel();
    _devicePoll?.cancel();
    _lanInput.dispose();
    _peerInput.dispose();
    // Leaves pairing mode: closes the socket and drops the wifi multicast lock. Anything
    // still in flight is finished by the Rust side on its own thread.
    widget.sync.lanStop();
    super.dispose();
  }

  /// Enters pairing mode for as long as this screen is open.
  Future<void> _startLan() async {
    // Polled whatever comes of this: with the daemon still starting there is no code yet, and
    // the poll is what picks it up.
    _lanPoll = Timer.periodic(_lanPollInterval, (_) => _pollLan());
    try {
      final code = await _enterLan();
      if (mounted) setState(() => _lanCode = code);
    } catch (e) {
      if (mounted) setState(() => _lanError = errorMessage(e));
    }
  }

  /// Pairing mode, unless the screen was left meanwhile: nobody would ever turn it off.
  Future<String?> _enterLan() async {
    final code = await widget.sync.lanStart();
    if (!mounted) await widget.sync.lanStop();
    return code;
  }

  /// Refreshes the displayed code and picks up devices that used it. The Rust side has
  /// already registered them; this only has to say so and redraw the list.
  Future<void> _pollLan() async {
    if (_polling) return;
    _polling = true;
    try {
      final code = await widget.sync.lanCode();
      if (code == null) {
        // Backgrounding the app leaves pairing mode; coming back re-enters it. Null again
        // just means the daemon is not up yet, and the next tick tries once more.
        final restarted = await _enterLan();
        if (mounted && restarted != _lanCode) {
          setState(() {
            _lanCode = restarted;
            _lanError = null;
          });
        }
        return;
      }
      final paired = await widget.sync.lanPollPaired();
      if (!mounted) return;
      setState(() {
        _lanCode = code;
        if (paired.isNotEmpty) _lanMessage = widget.strings.lanDone;
      });
      if (paired.isNotEmpty) await _reloadDevices();
    } catch (e) {
      debugPrint('lan poll failed: $e');
    } finally {
      _polling = false;
    }
  }

  /// Joiner side: broadcast for the device showing the typed code.
  Future<void> _joinLan() async {
    final code = _lanInput.text.trim();
    // Six digits or nothing: anything else only failed after the whole network wait.
    if (code.length != 6 || _joining) return;
    setState(() {
      _joining = true;
      _lanMessage = widget.strings.lanSearching;
    });
    try {
      final peer = await widget.sync.lanJoin(code);
      if (!mounted) return;
      setState(() {
        _lanMessage = peer == null ? widget.strings.lanNotFound : widget.strings.lanDone;
        if (peer != null) _lanInput.clear();
      });
      if (peer != null) await _reloadDevices();
    } catch (e) {
      // A malformed code is rejected by the core, in the user's language.
      if (mounted) setState(() => _lanMessage = errorMessage(e));
    } finally {
      if (mounted) setState(() => _joining = false);
    }
  }

  Future<void> _reloadDevices() async {
    try {
      final devices = await widget.sync.devices();
      if (mounted) setState(() => _devices = devices);
    } catch (e) {
      debugPrint('could not list devices: $e');
    }
  }

  Future<void> _copyCode() async {
    final code = widget.sync.pairingCode;
    if (code == null) return;
    await Clipboard.setData(ClipboardData(text: code));
    if (!mounted) return;
    ScaffoldMessenger.of(context).showSnackBar(
      SnackBar(content: Text(widget.strings.copied)),
    );
  }

  Future<void> _scan() async {
    final peer = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        builder: (_) => ScanScreen(strings: widget.strings, sync: widget.sync),
      ),
    );
    if (peer != null) await _startWaiting(peer);
    await _reloadDevices();
  }

  /// Registers a peer from a code that was typed or pasted.
  ///
  /// The same half of pairing that scanning does — the core validates the code and does the
  /// registering — for the cases a camera cannot cover: a device with no working camera, a
  /// desktop across the room whose QR is not in front of you, or a code sent in a message.
  Future<void> _addTypedPeer() async {
    final raw = _peerInput.text.trim();
    if (raw.isEmpty || _adding) return;
    setState(() => _adding = true);
    final messenger = ScaffoldMessenger.of(context);
    try {
      final peer = await widget.sync.pairWith(raw);
      _peerInput.clear();
      await _startWaiting(peer);
      await _reloadDevices();
    } catch (e) {
      // The core's message says what is wrong with the code; show it as it is.
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
    } finally {
      if (mounted) setState(() => _adding = false);
    }
  }

  /// Enters the waiting state for a peer that has just been registered.
  ///
  /// Scanning only did this device's half: it is dialling a device that has never heard of
  /// it, and nothing syncs until that device allows the request.
  Future<void> _startWaiting(String peer) async {
    String code = '';
    try {
      code = await widget.sync.verificationCode(peer);
    } catch (e) {
      // Without our own device id there is nothing to derive it from. The request still
      // works; only the code the user would compare is missing.
      debugPrint('could not derive the verification code: $e');
    }
    if (!mounted) return;
    setState(() {
      _waitingPeer = peer;
      _waitingCode = code;
      _connectedPolls = 0;
      _lanMessage = null;
    });
  }

  void _stopWaiting({String? message}) {
    if (!mounted) return;
    setState(() {
      _waitingPeer = null;
      _waitingCode = null;
      _connectedPolls = 0;
      if (message != null) _lanMessage = message;
    });
  }

  /// Redraws who is connected, and sees whether the device we asked has let us in yet.
  Future<void> _pollDevices() async {
    // While the daemon restarts there is nothing to read, and the list stays as it was.
    if (_readingDevices || !widget.sync.running) return;
    _readingDevices = true;
    final peer = _waitingPeer;
    try {
      final devices = await widget.sync.devices();
      if (!mounted) return;
      setState(() => _devices = devices);
      if (peer == null || _waitingPeer != peer) return;
      final up = devices.any((d) => d.id == peer && d.connected);
      _connectedPolls = up ? _connectedPolls + 1 : 0;
      if (_connectedPolls >= _linkedPolls) {
        _stopWaiting(message: widget.strings.pairConnected);
      }
    } catch (e) {
      debugPrint('could not list devices: $e'); // the next poll asks again
    } finally {
      _readingDevices = false;
    }
  }

  Future<void> _approve(FfiPendingDevice device) async {
    try {
      await widget.sync.approveDevice(device.id);
    } catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(errorMessage(e))));
    }
    await _reloadDevices();
  }

  Future<void> _reject(FfiPendingDevice device) async {
    try {
      await widget.sync.rejectDevice(device.id);
    } catch (e) {
      debugPrint('could not reject the request: $e');
    }
  }

  Future<void> _unpair(FfiSharedDevice device) async {
    // The removal is written into the synced vault and only a fresh pairing undoes it.
    final sure = await confirmAction(
      context,
      message: widget.strings.unpairWarning,
      confirm: widget.strings.unpair,
      cancel: widget.strings.cancel,
    );
    if (!sure || !mounted) return;
    try {
      await widget.sync.unpair(device.id);
      // Nobody is left to wait for: its code stayed up for good.
      if (device.id == _waitingPeer) _stopWaiting();
    } catch (e) {
      if (!mounted) return;
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(errorMessage(e))));
    }
    await _reloadDevices();
  }

  @override
  Widget build(BuildContext context) {
    return Scaffold(
      appBar: AppBar(
        title: Text(widget.strings.syncDevices),
        actions: [
          IconButton(
            icon: const Icon(Icons.refresh),
            tooltip: widget.strings.syncNow,
            onPressed: _reloadDevices,
          ),
        ],
      ),
      body: ListenableBuilder(
        listenable: widget.sync,
        builder: (context, _) => ListView(
          padding: pagePadding(context, top: 16),
          children: [
            // Requests first: someone is standing at another device waiting for this tap.
            for (final request in widget.sync.pending) ...[
              _requestCard(context, request),
              const SizedBox(height: 12),
            ],
            // Not ready (starting, off, failed) says so first; ready, it is at most a note that
            // Wi-Fi-only is holding things back.
            _status(context),
            if (_waitingPeer != null) ...[
              const SizedBox(height: 12),
              _card(context, _waitingSection(context)),
            ],
            // The easy way first — six digits on the same Wi-Fi — in a card of its own; the
            // long code for other networks after it. The desktop's panel is in the same
            // order, same-Wi-Fi tab first.
            //
            // Every section is a card, the easy one a shade stronger: the first was a card and
            // the other two plain text under dividers, which read as one section and a
            // leftover page.
            if (_lanCode != null || _lanMessage != null || _lanError != null) ...[
              const SizedBox(height: 8),
              _card(context, _lanSection(context), strong: true),
            ],
            if (widget.sync.pairingCode != null) ...[
              const SizedBox(height: 12),
              _card(context, _remoteSection(context, widget.sync.pairingCode!)),
            ],
            const SizedBox(height: 12),
            _card(context, _devicesSection(context)),
          ],
        ),
      ),
    );
  }

  /// One section of this screen on its own rounded panel.
  Widget _card(BuildContext context, Widget child, {bool strong = false}) {
    final scheme = Theme.of(context).colorScheme;
    return Container(
      padding: const EdgeInsets.all(16),
      decoration: BoxDecoration(
        color:
            strong ? scheme.surfaceContainerHighest : scheme.surfaceContainer,
        borderRadius: BorderRadius.circular(18),
      ),
      child: child,
    );
  }

  /// The devices already paired, each with a way to let it go.
  Widget _devicesSection(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        // Not `syncDevices` — that is this screen's own title, and the same words twice
        // on one screen read as a heading that lost its section. This one is the list of
        // devices already paired.
        Text(widget.strings.connectedDevices,
            style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        if (_devices.isEmpty)
          Prose(widget.strings.noDevices,
              style: Theme.of(context).textTheme.bodySmall)
        else
          for (final device in _devices)
            ListTile(
              contentPadding: EdgeInsets.zero,
              leading: Icon(
                device.connected ? Icons.link : Icons.link_off,
                color: device.connected ? Colors.green : null,
              ),
              // A device that never named itself goes by the start of its id, as the desktop
              // shows it: the whole 63 characters ran over three lines of a phone row.
              title: Text(device.name.isEmpty
                  ? '${String.fromCharCodes(device.id.runes.take(7))}…'
                  : device.name),
              subtitle: Text(device.connected
                  ? widget.strings.connected
                  : widget.strings.disconnected),
              trailing: IconButton(
                icon: const Icon(Icons.delete_outline),
                tooltip: widget.strings.unpair,
                onPressed: () => _unpair(device),
              ),
            ),
      ],
    );
  }

  /// Pairing over the local network: six digits instead of a 63-character device id.
  ///
  /// Both directions are offered because either device can be the one doing the typing, and
  /// whichever way round it goes, one exchange registers **both** sides.
  Widget _lanSection(BuildContext context) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(widget.strings.lanPairing,
            style: Theme.of(context).textTheme.titleMedium),
        if (_lanCode != null) ...[
          const SizedBox(height: 8),
          Text(widget.strings.lanMyCode,
              style: Theme.of(context).textTheme.bodySmall),
          const SizedBox(height: 4),
          Text(
            // In two groups of three, the way a code is read aloud across a room.
            _lanCode!.length == 6
                ? '${_lanCode!.substring(0, 3)} ${_lanCode!.substring(3)}'
                : _lanCode!,
            style: const TextStyle(
              fontSize: 40,
              fontWeight: FontWeight.w700,
              letterSpacing: 4,
              fontFeatures: [ui.FontFeature.tabularFigures()],
            ),
          ),
        ],
        const SizedBox(height: 12),
        Row(
          children: [
            Expanded(
              child: TextField(
                controller: _lanInput,
                keyboardType: TextInputType.number,
                // Typed or pasted the way it is shown, "123 456": the space took the last
                // digit's place.
                inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                maxLength: 6,
                decoration: InputDecoration(
                  labelText: widget.strings.lanEnterCode,
                  counterText: '',
                  // The card behind is the fields' own fill colour; this one sits on it.
                  fillColor: Theme.of(context).colorScheme.surface,
                ),
                onSubmitted: (_) => _joinLan(),
              ),
            ),
            const SizedBox(width: 12),
            ListenableBuilder(
              listenable: _lanInput,
              builder: (context, _) => FilledButton(
                onPressed: _joining || _lanInput.text.length != 6 ? null : _joinLan,
                child: Text(widget.strings.lanConnect),
              ),
            ),
          ],
        ),
        if (_lanMessage ?? _lanError case final message?)
          Padding(
            padding: const EdgeInsets.only(top: 4),
            child: Prose(message,
                style: Theme.of(context).textTheme.bodySmall),
          ),
      ],
    );
  }

  /// One incoming request, with the comparison the user is being asked to make.
  ///
  /// A card rather than a dialog: a request can arrive at any moment, and a dialog thrown
  /// over whatever the user was doing is how people tap "allow" without reading it.
  Widget _requestCard(BuildContext context, FfiPendingDevice request) {
    final s = widget.strings;
    final scheme = Theme.of(context).colorScheme;
    return Card(
      color: scheme.secondaryContainer,
      margin: EdgeInsets.zero,
      child: Padding(
        padding: const EdgeInsets.all(16),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(
              children: [
                const Icon(Icons.device_unknown, size: 20),
                const SizedBox(width: 8),
                Expanded(
                  child: Text(s.pairRequest,
                      style: Theme.of(context).textTheme.titleMedium),
                ),
              ],
            ),
            const SizedBox(height: 12),
            // The name is the asking device's own choice, so it never stands in for the id.
            if (request.name.isNotEmpty)
              Text(request.name, style: Theme.of(context).textTheme.bodyLarge),
            Text(s.deviceId, style: Theme.of(context).textTheme.labelSmall),
            SelectableText(
              request.id,
              style: const TextStyle(fontFamily: 'monospace', fontSize: 11),
            ),
            const SizedBox(height: 12),
            Prose(s.pairVerify, style: Theme.of(context).textTheme.bodySmall),
            const SizedBox(height: 4),
            Center(
              child: Text(
                request.verificationCode,
                style: const TextStyle(
                  fontFamily: 'monospace',
                  fontSize: 28,
                  fontWeight: FontWeight.bold,
                  letterSpacing: 3,
                ),
              ),
            ),
            const SizedBox(height: 8),
            Prose(s.pairRequestHint,
                style: Theme.of(context).textTheme.bodySmall),
            const SizedBox(height: 8),
            Row(
              mainAxisAlignment: MainAxisAlignment.end,
              children: [
                TextButton(
                  onPressed: () => _reject(request),
                  child: Text(s.reject),
                ),
                const SizedBox(width: 8),
                FilledButton(
                  onPressed: () => _approve(request),
                  child: Text(s.allow),
                ),
              ],
            ),
          ],
        ),
      ),
    );
  }

  /// The other side of the same moment: this device asked, and is waiting to be let in.
  Widget _waitingSection(BuildContext context) {
    final s = widget.strings;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            const SizedBox(
                width: 16,
                height: 16,
                child: CircularProgressIndicator(strokeWidth: 2)),
            const SizedBox(width: 12),
            Expanded(
              child: Text(s.pairWaiting,
                  style: Theme.of(context).textTheme.titleMedium),
            ),
          ],
        ),
        const SizedBox(height: 8),
        Prose(s.pairWaitingHint, style: Theme.of(context).textTheme.bodySmall),
        if ((_waitingCode ?? '').isNotEmpty) ...[
          const SizedBox(height: 12),
          Text(s.pairVerification,
              style: Theme.of(context).textTheme.labelSmall),
          Center(
            child: Text(
              _waitingCode!,
              style: const TextStyle(
                fontFamily: 'monospace',
                fontSize: 28,
                fontWeight: FontWeight.bold,
                letterSpacing: 3,
              ),
            ),
          ),
        ],
        const SizedBox(height: 8),
        Align(
          alignment: Alignment.centerRight,
          // The link itself is already registered and keeps retrying; this only takes the
          // panel down for someone who would rather not watch it.
          child: TextButton(
            onPressed: () => _stopWaiting(),
            child: Text(s.pairCancelWait),
          ),
        ),
      ],
    );
  }

  /// What the daemon is doing, while it is not simply running.
  Widget _status(BuildContext context) {
    final sync = widget.sync;
    if (!sync.available) {
      return Prose(widget.strings.syncUnavailable);
    }
    if (sync.starting || sync.idle) {
      return Row(
        children: [
          const SizedBox(
              width: 18,
              height: 18,
              child: CircularProgressIndicator(strokeWidth: 2)),
          const SizedBox(width: 12),
          Text(widget.strings.syncStarting),
        ],
      );
    }
    final code = sync.pairingCode;
    if (code == null) {
      // Started and failed: show the core's message rather than a bare "unavailable".
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(sync.error ?? widget.strings.syncUnavailable,
              style: TextStyle(color: Theme.of(context).colorScheme.error)),
          const SizedBox(height: 8),
          OutlinedButton(
              onPressed: sync.start, child: Text(widget.strings.syncNow)),
        ],
      );
    }
    // A folder held back by "Wi-Fi only" looks exactly like sync being broken, so the
    // reason is said here rather than left to be guessed at.
    if (sync.pausedForMetered) {
      return Row(children: [
        const Icon(Icons.pause_circle_outline, size: 18),
        const SizedBox(width: 8),
        Expanded(child: Text(widget.strings.pausedMetered)),
      ]);
    }
    return const SizedBox.shrink();
  }

  /// Pairing across networks: this device's long code (to copy or show as QR), a scanner for
  /// the other's, and a field to paste it into. Below the same-network way, which is the one
  /// most people want and was a screen further down.
  Widget _remoteSection(BuildContext context, String code) {
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(widget.strings.otherNetwork,
            style: Theme.of(context).textTheme.titleMedium),
        const SizedBox(height: 8),
        Text(widget.strings.myCode,
            style: Theme.of(context).textTheme.bodySmall),
        const SizedBox(height: 8),
        SelectableText(code, style: const TextStyle(fontFamily: 'monospace')),
        const SizedBox(height: 8),
        Wrap(
          spacing: 8,
          children: [
            OutlinedButton.icon(
              onPressed: _copyCode,
              icon: const Icon(Icons.copy, size: 18),
              label: Text(widget.strings.copy),
            ),
            FilledButton.icon(
              onPressed: _scan,
              icon: const Icon(Icons.qr_code_scanner, size: 18),
              label: Text(widget.strings.scanQr),
            ),
          ],
        ),
        const SizedBox(height: 16),
        Prose(widget.strings.peerCodeHint,
            style: Theme.of(context).textTheme.bodySmall),
        const SizedBox(height: 8),
        Row(
          children: [
            Expanded(
              child: TextField(
                controller: _peerInput,
                autocorrect: false,
                enableSuggestions: false,
                decoration: InputDecoration(
                  labelText: widget.strings.peerCode,
                  // On the card it sits on, as the six-digit field above does; with the card's
                  // own colour the field had no edge at all.
                  fillColor: Theme.of(context).colorScheme.surface,
                ),
                onSubmitted: (_) => _addTypedPeer(),
              ),
            ),
            const SizedBox(width: 12),
            // Nothing to register until something is typed, like the six-digit button.
            ListenableBuilder(
              listenable: _peerInput,
              builder: (context, _) => FilledButton(
                onPressed: _adding || _peerInput.text.trim().isEmpty ? null : _addTypedPeer,
                child: Text(widget.strings.addDevice),
              ),
            ),
          ],
        ),
      ],
    );
  }
}

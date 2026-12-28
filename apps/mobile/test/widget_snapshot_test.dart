import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:ymemo_mobile/home_widgets.dart';
import 'package:ymemo_mobile/src/rust/api.dart';
import 'package:ymemo_mobile/src/rust/frb_generated.dart';

class _Vault implements RustLibApi {
  /// What the user has arranged comes last, in their order and not by when it was edited.
  String arranged = '';

  @override
  Future<List<FfiMemo>> crateApiMemoList() async {
    final all = _memos;
    return [...all.where((m) => m.id != arranged), ...all.where((m) => m.id == arranged)];
  }

  List<FfiMemo> get _memos => [
        for (var i = 0; i < 150; i++)
          FfiMemo(
            id: 'm$i',
            title: 'memo $i',
            body: '',
            color: 'yellow',
            opacity: 100,
            groupId: i == 140 ? 'f' : '',
            hasPhoto: false, hasFile: false, markdown: false,
            createdAt: 0,
            updatedAt: 150 - i,
          ),
      ];
  @override
  Future<List<FfiGroup>> crateApiGroupList() async =>
      [const FfiGroup(id: 'f', name: 'folder', parentId: '', color: 'blue', createdAt: 0, updatedAt: 0)];
  @override
  Future<List<FfiGroup>> crateApiGroupChildren({required String parentId}) => crateApiGroupList();
  @override
  Future<String> crateApiVaultName() async => '';

  @override
  dynamic noSuchMethod(Invocation i) => super.noSuchMethod(i);
}

void main() {
  // A note widget set to an old memo showed the most recent one instead.
  test('memos a widget is set to are published however old they are', () async {
    final vault = _Vault();
    RustLib.initMock(api: vault);
    String? sent;
    var memo = 'm120';
    TestWidgetsFlutterBinding.ensureInitialized().defaultBinaryMessenger.setMockMethodCallHandler(
        const MethodChannel('dev.ymemo/native'), (call) async {
      if (call.method == 'widgetPublish') sent = call.arguments as String;
      if (call.method == 'widgetPinned') {
        return {
          'memos': [memo],
          'folders': ['f'],
        };
      }
      return null;
    });
    await publishWidgets();
    final memos = [for (final m in jsonDecode(sent!)['memos'] as List) (m as Map)['id']];
    expect(memos, [for (var i = 0; i < 100; i++) 'm$i', 'm120', 'm140']);

    // With the vault as it was, only a widget set to something else publishes again.
    sent = null;
    await publishIfPinsChanged();
    expect(sent, isNull);
    memo = 'm130';
    await publishIfPinsChanged();
    expect(sent, contains('"m130"'));

    // The one edited last is first, wherever it was dragged to in the app.
    vault.arranged = 'm0';
    await publishWidgets();
    final first = (jsonDecode(sent!)['memos'] as List).first as Map;
    expect((first['id'], first['order']), ('m0', 149));
  });
}

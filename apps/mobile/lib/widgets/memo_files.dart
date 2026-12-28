/// The files on a memo: each opened in another app, saved out, or taken off.
library;

import 'package:flutter/material.dart';

import '../errors.dart';
import '../host.dart' as host;
import '../opened_files.dart';
import '../src/rust/api.dart';

/// "820 B", "12 KB", "3.4 MB". **As `size_text` on the desktop.**
String sizeText(int bytes) {
  if (bytes < 1024) return '$bytes B';
  if (bytes < 1024 * 1024) return '${(bytes / 1024).ceil()} KB';
  return '${(bytes / 1024 / 1024).toStringAsFixed(1)} MB';
}

class MemoFiles extends StatelessWidget {
  const MemoFiles({
    super.key,
    required this.strings,
    required this.files,
    required this.ink,
    required this.onRemove,
  });

  final FfiStrings strings;
  final List<FfiFile> files;
  final Color ink;
  final void Function(FfiFile file) onRemove;

  Future<void> _open(BuildContext context, FfiFile file) async {
    final messenger = ScaffoldMessenger.of(context);
    void say(String template) => messenger.showSnackBar(
        SnackBar(content: Text(template.replaceAll('{name}', file.name))));
    try {
      if (!await OpenedFiles.show(file)) say(strings.fileNotOpened);
    } catch (e) {
      debugPrint('could not open a file: $e');
      say(strings.fileUnreadable);
    }
  }

  Future<void> _save(BuildContext context, FfiFile file) async {
    final messenger = ScaffoldMessenger.of(context);
    try {
      final saved = await host.createFile(
        name: file.safeName,
        mime: '',
        write: (fd) => fileSave(id: file.id, fd: fd),
      );
      if (saved == null) return;
      messenger.showSnackBar(
          SnackBar(content: Text(saved ? strings.photoSaved : strings.photoSaveFailed)));
    } catch (e) {
      messenger.showSnackBar(SnackBar(content: Text(errorMessage(e))));
    }
  }

  @override
  Widget build(BuildContext context) => SingleChildScrollView(
        child: Column(
          children: [
            for (final file in files)
              Padding(
                key: ValueKey(file.id),
                padding: const EdgeInsets.only(top: 6),
                child: Material(
                  color: ink.withValues(alpha: 0.08),
                  borderRadius: BorderRadius.circular(10),
                  clipBehavior: Clip.antiAlias,
                  child: InkWell(
                    onTap: file.missing ? null : () => _open(context, file),
                    child: Row(
                      children: [
                        const SizedBox(width: 10),
                        Icon(Icons.insert_drive_file_outlined, size: 20, color: ink),
                        const SizedBox(width: 8),
                        Expanded(
                          child: Text(file.name, maxLines: 1, overflow: TextOverflow.ellipsis),
                        ),
                        const SizedBox(width: 8),
                        Text(
                          file.missing ? strings.fileMissing : sizeText(file.size),
                          style: Theme.of(context).textTheme.bodySmall,
                        ),
                        PopupMenuButton<bool>(
                          onSelected: (save) => save ? _save(context, file) : onRemove(file),
                          itemBuilder: (context) => [
                            PopupMenuItem(
                                value: true,
                                enabled: !file.missing,
                                child: Text(strings.fileSave)),
                            PopupMenuItem(value: false, child: Text(strings.fileRemove)),
                          ],
                        ),
                      ],
                    ),
                  ),
                ),
              ),
          ],
        ),
      );
}

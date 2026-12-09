import 'dart:convert';

class RecoveryCodeEntry {
  final String code;
  final bool used;

  const RecoveryCodeEntry({required this.code, this.used = false});

  RecoveryCodeEntry copyWith({String? code, bool? used}) {
    return RecoveryCodeEntry(
      code: code ?? this.code,
      used: used ?? this.used,
    );
  }

  Map<String, dynamic> toJson() => <String, dynamic>{
        'code': code,
        'used': used,
      };
}

List<RecoveryCodeEntry> parseRecoveryCodes(String raw) {
  final trimmed = raw.trim();
  if (trimmed.isEmpty) return const <RecoveryCodeEntry>[];

  if (trimmed.startsWith('[')) {
    try {
      final decoded = jsonDecode(trimmed);
      if (decoded is List) {
        final seen = <String>{};
        final out = <RecoveryCodeEntry>[];
        for (final entry in decoded) {
          final String code;
          final bool used;
          if (entry is String) {
            code = entry.trim();
            used = false;
          } else if (entry is Map) {
            code = (entry['code'] ?? '').toString().trim();
            used = entry['used'] == true;
          } else {
            continue;
          }
          if (code.isEmpty || !seen.add(code)) continue;
          out.add(RecoveryCodeEntry(code: code, used: used));
        }
        return out;
      }
    } catch (_) {
      // Fallback to plain-text parsing
    }
  }

  final groupedRe = RegExp(r'^[A-Za-z0-9]{3,6}(?:[\s-][A-Za-z0-9]{3,6}){1,3}$');
  final bulletPrefixRe = RegExp(r'^[\d.)\-•*\s]+(?=[A-Za-z0-9]{4,})');
  final seen = <String>{};
  final out = <RecoveryCodeEntry>[];

  for (final line in trimmed.split(RegExp(r'[\r\n,;\t]+'))) {
    final cleaned = line.trim().replaceFirst(bulletPrefixRe, '').trim();
    if (cleaned.isEmpty) continue;
    if (groupedRe.hasMatch(cleaned)) {
      if (seen.add(cleaned)) {
        out.add(RecoveryCodeEntry(code: cleaned));
      }
    } else {
      for (final part in cleaned.split(RegExp(r'\s+'))) {
        if (part.length >= 4 && part.length <= 64 && seen.add(part)) {
          out.add(RecoveryCodeEntry(code: part));
        }
      }
    }
  }
  return out;
}

String serializeRecoveryCodes(List<RecoveryCodeEntry> entries) {
  final seen = <String>{};
  final normalized = <Map<String, dynamic>>[];
  for (final entry in entries) {
    final code = entry.code.trim();
    if (code.isEmpty || !seen.add(code)) continue;
    normalized.add(<String, dynamic>{'code': code, 'used': entry.used});
  }
  return jsonEncode(normalized);
}

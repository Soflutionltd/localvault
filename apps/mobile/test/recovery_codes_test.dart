import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/utils/recovery_codes.dart';

void main() {
  test('parseRecoveryCodes handles plain text and JSON roundtrip', () {
    final parsed = parseRecoveryCodes('AA111-BB222\nCC333-DD444\nAA111-BB222');
    expect(parsed.length, 2);
    expect(parsed[0].code, 'AA111-BB222');
    expect(parsed[0].used, isFalse);

    final serialized = serializeRecoveryCodes(<RecoveryCodeEntry>[
      parsed[0].copyWith(used: true),
      parsed[1],
    ]);
    final reloaded = parseRecoveryCodes(serialized);
    expect(reloaded.length, 2);
    expect(reloaded[0].used, isTrue);
    expect(reloaded[1].used, isFalse);
  });
}

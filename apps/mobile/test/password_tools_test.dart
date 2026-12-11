import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/models/categories.dart';
import 'package:mobile/utils/password_tools.dart';

void main() {
  test('password strength evaluates weak, medium, good, and strong passwords', () {
    expect(evaluatePasswordStrength('').score, 0);
    expect(evaluatePasswordStrength('12345').score, 1);
    expect(evaluatePasswordStrength('aaaaaaaaaaaa').score, 1);
    expect(evaluatePasswordStrength('Bonjour123').score, 2);
    expect(evaluatePasswordStrength('Tr4vail!2026#x').score, greaterThanOrEqualTo(3));
    expect(evaluatePasswordStrength('K9#mP2\$vQ8!xR4@nL7&z').score, 4);
  });

  test('memorable password generator respects word count, separator, and digit', () {
    final pw = generateMemorablePassword(
      words: 5,
      separator: '-',
      capitalize: true,
      includeDigit: true,
    );
    final parts = pw.split('-');
    expect(parts.length, 5);
    expect(RegExp(r'\d').hasMatch(pw), isTrue);
    expect(parts.every((p) => p.isNotEmpty && p[0] == p[0].toUpperCase()), isTrue);
  });

  test('PIN generator returns numeric string of requested length', () {
    final pin = generatePinCode(length: 8);
    expect(pin.length, 8);
    expect(RegExp(r'^\d{8}$').hasMatch(pin), isTrue);
  });

  test('item templates cover all 6 groups, 6 featured cards, and valid ItemKinds', () {
    final validKinds = kCategories.map((c) => c.id).toSet();
    expect(kItemTemplates.length, 22);
    expect(kFeaturedItemTemplates.length, 6);
    for (final tpl in kItemTemplates) {
      expect(validKinds.contains(tpl.kind), isTrue, reason: 'invalid kind for ${tpl.id}');
      expect(kItemTemplateGroups.contains(tpl.group), isTrue, reason: 'invalid group for ${tpl.id}');
    }
  });
}

import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/screens/home_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';

void main() {
  test('transfer confirms exactly one source without showing any credentials', () {
    expect(credentialTransferSource('{"accounts":[]}'), isNull);
    expect(credentialTransferSource('{"accounts":[{},{}]}'), isNull);
    expect(
      credentialTransferSource(
        '{"exporter":"Example","accounts":[{"email":"user@example.com","items":[{"password":"private"}]}]}',
      ),
      'Example · user@example.com',
    );
  });

  test('transfer reports outstanding items in both languages', () {
    final report = MobileCxfReport(
      exporter: 'Example',
      passwordsAdded: BigInt.zero,
      totpsAdded: BigInt.zero,
      itemsCreated: BigInt.zero,
      itemsUpdated: BigInt.one,
      itemsDeferred: BigInt.two,
      passkeysImported: BigInt.one,
      passkeysSkipped: BigInt.zero,
      totalItems: BigInt.from(3),
    );
    expect(credentialTransferSummary(report, french: true), contains('À vérifier : 2'));
    expect(credentialTransferSummary(report, french: false), contains('To review 2'));
  });
}

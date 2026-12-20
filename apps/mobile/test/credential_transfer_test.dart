import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/screens/home_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/transfer_picker.dart';

void main() {
  test(
    'transfer confirms exactly one source without showing any credentials',
    () {
      expect(credentialTransferSource('{"accounts":[]}'), isNull);
      expect(credentialTransferSource('{"accounts":[{},{}]}'), isNull);
      expect(
        credentialTransferSource(
          '{"exporter":"Example","accounts":[{"email":"user@example.com","items":[{"password":"private"}]}]}',
        ),
        'Example · user@example.com',
      );
    },
  );

  testWidgets('transfer reports outstanding items in both languages', (
    tester,
  ) async {
    final report = MobileCxfReport(
      exporter: 'Example',
      passwordsAdded: BigInt.zero,
      totpsAdded: BigInt.zero,
      itemsCreated: BigInt.zero,
      itemsUpdated: BigInt.one,
      itemsDeferred: BigInt.two,
      deferredUnassigned: BigInt.zero,
      deferredMissingVault: BigInt.zero,
      deferredAmbiguousVault: BigInt.one,
      deferredReadOnly: BigInt.zero,
      deferredUnsupported: BigInt.zero,
      deferredInvalidTotp: BigInt.one,
      deferredUnmatchedLogin: BigInt.zero,
      passkeysImported: BigInt.one,
      passkeysCount: BigInt.from(26),
      passkeyDatesRepaired: BigInt.one,
      passkeysRepeated: BigInt.two,
      passkeysDeferred: BigInt.from(18),
      passkeysUnmatched: BigInt.from(14),
      passkeysVaultDeferred: BigInt.from(4),
      passkeysSkipped: BigInt.from(6),
      totalItems: BigInt.from(3),
    );
    expect(passkeyReportRows(report).map((row) => row.value), [
      '26',
      '1',
      '4',
      '1',
      '2',
      '18',
      '14',
      '4',
    ]);
    expect(
      credentialTransferSummary(report, french: true),
      contains('Clés d’accès non importées : 18'),
    );
    expect(
      credentialTransferSummary(report, french: true),
      contains('À vérifier : 2'),
    );
    expect(
      credentialTransferSummary(report, french: false),
      contains('To review: 2'),
    );
  });
}

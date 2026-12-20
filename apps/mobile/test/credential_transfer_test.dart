import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/widgets/transfer_status.dart';
import 'package:mobile/widgets/transfer_page.dart';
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
      review: [
        MobileTransferIssue(
          label: 'example.org',
          source: 'Demo',
          passkeys: BigInt.one,
          reason: 'ambiguous_vault',
        ),
        MobileTransferIssue(
          label: 'second.example',
          source: 'Demo',
          passkeys: BigInt.zero,
          reason: 'invalid_totp',
        ),
      ],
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
    await tester.pumpWidget(
      MaterialApp(
        home: TransferResultPage(
          count: BigInt.one,
          caption: 'Partial import',
          partial: true,
          summary: TransferSummary(report),
          details: passkeyReportRows(report),
        ),
      ),
    );
    expect(find.text('Partial import'), findsOneWidget);
    expect(find.text('Done').hitTestable(), findsOneWidget);
    await tester.ensureVisible(find.text('Passkeys not imported'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Passkeys not imported'));
    await tester.pumpAndSettle();
    expect(find.text('example.org'), findsOneWidget);
    expect(find.text('second.example'), findsNothing);
    expect(find.text('Unidentified passkeys'), findsOneWidget);
    expect(find.text('Passkeys · 17'), findsOneWidget);
    expect(find.textContaining('Multiple possible vaults'), findsOneWidget);
    await tester.tap(find.byTooltip('Back'));
    await tester.pumpAndSettle();
    await tester.ensureVisible(find.text('Entries to review'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Entries to review'));
    await tester.pumpAndSettle();
    expect(find.text('second.example'), findsOneWidget);
  });

  testWidgets(
    'export requires the selected account name and allows cancellation',
    (tester) async {
      bool? approved;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Builder(
              builder: (context) => TextButton(
                onPressed: () async {
                  approved = await Navigator.push<bool>(
                    context,
                    MaterialPageRoute(
                      builder: (_) =>
                          const ExportApprovalPage(name: 'Demo', vaults: 2),
                    ),
                  );
                },
                child: const Text('Open'),
              ),
            ),
          ),
        ),
      );
      for (final confirm in [false, true]) {
        await tester.tap(find.text('Open'));
        await tester.pumpAndSettle();
        final action = find.widgetWithText(FilledButton, 'Start export');
        expect(tester.widget<FilledButton>(action).onPressed, isNull);
        await tester.enterText(find.byType(TextField), 'Other');
        await tester.pump();
        expect(tester.widget<FilledButton>(action).onPressed, isNull);
        await tester.enterText(find.byType(TextField), 'Demo');
        await tester.pump();
        expect(tester.widget<FilledButton>(action).onPressed, isNotNull);
        await tester.tap(confirm ? action : find.byTooltip('Back'));
        await tester.pumpAndSettle();
        expect(approved, confirm);
      }
    },
  );

  testWidgets('import cannot be dismissed while saving', (tester) async {
    final saved = ValueNotifier(false);
    addTearDown(saved.dispose);
    await tester.pumpWidget(
      MaterialApp(home: ImportProgressPage(routes: 7, saved: saved)),
    );
    expect(find.text('Saving entries'), findsOneWidget);
    expect(find.byType(CircularProgressIndicator), findsOneWidget);
    expect(
      await Navigator.maybePop(tester.element(find.text('Saving entries'))),
      isTrue,
    );
    saved.value = true;
    await tester.pump();
    expect(find.text('Entries processed'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });
}

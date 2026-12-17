import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/account_totp_page.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/src/rust/frb_generated.dart';
import 'package:qr_flutter/qr_flutter.dart';

class _Vault implements RustLibApi {
  bool enabled = false;
  bool canCreate = true;
  int setups = 0;
  int searches = 0;
  int otherDevices = 0;
  Completer<int>? pending;

  @override
  Future<MobileTotpContext> crateApiVaultAccountTotpContext() async =>
      MobileTotpContext(
        canCreate: canCreate,
        accountName: 'Demo',
        accountEmail: '',
        otherDevices: otherDevices,
      );

  @override
  Future<bool> crateApiVaultAccountTotpEnabled() async => enabled;

  @override
  Future<bool> crateApiVaultAccountTotpReady() async => false;

  @override
  Future<int> crateApiVaultSyncNow() async {
    searches++;
    if (pending != null) return pending!.future;
    return 0;
  }

  @override
  Future<MobileTotpSetup> crateApiVaultBeginAccountTotp() async {
    setups++;
    return const MobileTotpSetup(secret: 'fixture', otpauthUri: 'test');
  }

  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  final vault = _Vault();
  setUpAll(() => RustLib.initMock(api: vault));
  setUp(() {
    vault.enabled = false;
    vault.otherDevices = 0;
    vault.pending = null;
    vault.canCreate = true;
    vault.searches = 0;
    vault.setups = 0;
  });

  Future<void> start(WidgetTester tester) async {
    await tester.pumpWidget(
      const MaterialApp(home: AccountTotpPage(mandatory: true)),
    );
    await tester.pumpAndSettle();
  }

  testWidgets(
    'a linked Mac can be scanned on the first frame without waiting for sync',
    (tester) async {
      vault.canCreate = false;
      vault.pending = Completer<int>();
      await tester.pumpWidget(
        const MaterialApp(home: AccountTotpPage(mandatory: true)),
      );
      await tester.pump();
      expect(vault.searches, 0);
      final button = tester.widget<FilledButton>(
        find.byWidgetPredicate((widget) => widget is FilledButton),
      );
      expect(button.onPressed, isNotNull);
      expect(find.text('Scan the QR code on my Mac'), findsOneWidget);
      expect(find.textContaining('Set up another device'), findsOneWidget);
      expect(find.byType(CircularProgressIndicator), findsNothing);
      expect(vault.setups, 0);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets(
    'a slow peer does not delay a factor already delivered by another device',
    (tester) async {
      vault.canCreate = false;
      vault.otherDevices = 1;
      vault.pending = Completer<int>();
      await tester.pumpWidget(
        const MaterialApp(home: AccountTotpPage(mandatory: true)),
      );
      await tester.pump();
      expect(vault.searches, 1);
      expect(find.byIcon(Icons.qr_code_scanner), findsNothing);
      vault.enabled = true;
      await tester.pump(const Duration(seconds: 3));
      await tester.pump();
      expect(find.text('Verify my code'), findsOneWidget);
      expect(
        tester
            .widget<FilledButton>(
              find.byWidgetPredicate((widget) => widget is FilledButton),
            )
            .onPressed,
        isNotNull,
      );
      vault.pending!.complete(1);
      await tester.pumpAndSettle();
      expect(find.text('Verify my code'), findsOneWidget);
      expect(vault.setups, 0);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets(
    'a signed reset delivered later refreshes the available actions',
    (tester) async {
      vault.canCreate = false;
      await start(tester);
      expect(find.text('Set up a new code'), findsNothing);
      vault.canCreate = true;
      await tester.pump(const Duration(seconds: 4));
      await tester.pumpAndSettle();
      expect(find.text('Set up a new code'), findsOneWidget);
      expect(vault.setups, 0);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets('no recognized devices still searches without generating a QR', (
    tester,
  ) async {
    await start(tester);
    expect(vault.searches, 1);
    expect(vault.setups, 0);
    expect(find.byType(QrImageView), findsNothing);
    expect(find.byIcon(Icons.qr_code_scanner), findsNothing);
    expect(find.text('Scan the QR code on my Mac'), findsNothing);
    expect(find.text('Set up a new code'), findsOneWidget);
    await tester.tap(find.text('Set up a new code'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(vault.setups, 0);
    vault.enabled = true;
    await tester.pump(const Duration(seconds: 4));
    await tester.pumpAndSettle();
    expect(find.text('Verify my code'), findsOneWidget);
    expect(find.text('Set up a new code'), findsNothing);
    expect(vault.setups, 0);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('late delivery hides even an explicitly requested setup', (
    tester,
  ) async {
    await start(tester);
    await tester.tap(find.text('Set up a new code'));
    await tester.pumpAndSettle();
    await tester.tap(find.text('Create a new code'));
    await tester.pumpAndSettle();
    expect(vault.setups, 1);
    expect(find.byType(QrImageView), findsOneWidget);
    vault.enabled = true;
    await tester.pump(const Duration(seconds: 4));
    await tester.pumpAndSettle();
    expect(find.byType(QrImageView), findsNothing);
    expect(find.text('Verify my code'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('a legacy phone cannot create a replacement while offline', (
    tester,
  ) async {
    vault.canCreate = false;
    await start(tester);
    expect(find.text('Set up a new code'), findsNothing);
    expect(find.byIcon(Icons.qr_code_scanner), findsOneWidget);
    expect(vault.setups, 0);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('French recovery has no first-run assumption', (tester) async {
    vault.canCreate = false;
    tester.binding.platformDispatcher.localeTestValue = const Locale(
      'fr',
      'FR',
    );
    addTearDown(tester.binding.platformDispatcher.clearLocaleTestValue);
    await start(tester);
    expect(find.textContaining('Première fois'), findsNothing);
    expect(find.text('Scanner le QR code du Mac'), findsOneWidget);
    expect(find.textContaining('Configurer un autre appareil'), findsOneWidget);
    expect(find.text('Récupérer ma configuration'), findsNothing);
    await tester.pumpWidget(const SizedBox());
  });
}

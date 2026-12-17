import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/account_totp_page.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/src/rust/frb_generated.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:qr_flutter/qr_flutter.dart';

class _Vault implements RustLibApi {
  bool enabled = false;
  bool canCreate = true;
  int setups = 0;
  int searches = 0;
  int otherDevices = 0;
  Completer<int>? pending;
  Completer<String>? linked;
  int preparations = 0;
  bool ready = false;
  String? confirmedId;
  String? scannedQr;

  @override
  Future<String> crateApiVaultPrepareLinkedTotp() async {
    preparations++;
    if (linked == null) throw StateError('SYNC_FAILED');
    return linked!.future;
  }

  @override
  Future<void> crateApiVaultConfirmSyncedTotp({
    required String code,
    String? pairingQr,
    String? recoveryId,
  }) async {
    confirmedId = recoveryId;
    scannedQr = pairingQr;
    if (code != '123456') {
      throw StateError('Code 2FA incorrect ou déjà utilisé.');
    }
    ready = true;
  }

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
  Future<bool> crateApiVaultAccountTotpReady() async => ready;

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
    vault.linked = null;
    vault.preparations = 0;
    vault.confirmedId = null;
    vault.scannedQr = null;
    vault.ready = false;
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

  testWidgets('code throttling is distinct from a network failure', (
    tester,
  ) async {
    expect(deviceUnlockError('OTP_RATE_LIMIT'), contains('90 seconds'));
    tester.binding.platformDispatcher.localeTestValue = const Locale(
      'fr',
      'FR',
    );
    addTearDown(tester.binding.platformDispatcher.clearLocaleTestValue);
    expect(deviceUnlockError('OTP_RATE_LIMIT'), contains('90 secondes'));
  });

  testWidgets('a prior link asks directly for the code without a scan', (
    tester,
  ) async {
    vault.canCreate = false;
    vault.linked = Completer<String>()..complete('session');
    await tester.pumpWidget(const MaterialApp(home: SizedBox()));
    final navigator = tester.state<NavigatorState>(find.byType(Navigator));
    final verified = navigator.push<bool>(
      MaterialPageRoute(builder: (_) => const AccountTotpPage(mandatory: true)),
    );
    await tester.pumpAndSettle();
    expect(find.text('6-digit code'), findsOneWidget);
    expect(find.byIcon(Icons.qr_code_scanner), findsNothing);
    expect(vault.preparations, 1);
    expect(vault.searches, 0);
    expect(vault.ready, isFalse);
    await tester.enterText(find.byType(TextField), '123456');
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    expect(vault.confirmedId, 'session');
    expect(vault.scannedQr, isNull);
    expect(vault.ready, isTrue);
    expect(find.byType(AccountTotpPage), findsNothing);
    expect(await verified, isTrue);
    expect(vault.setups, 0);
  });

  testWidgets(
    'an offline link times out without consuming a code, then retries',
    (tester) async {
      vault.canCreate = false;
      final late = Completer<String>();
      vault.linked = late;
      await tester.pumpWidget(
        const MaterialApp(home: AccountTotpPage(mandatory: true)),
      );
      await tester.pump(const Duration(seconds: 11));
      await tester.pumpAndSettle();
      expect(find.textContaining('No response.'), findsOneWidget);
      expect(vault.confirmedId, isNull);
      expect(vault.setups, 0);
      vault.linked = Completer<String>()..complete('fresh');
      await tester.tap(find.text('Try again'));
      await tester.pumpAndSettle();
      late.complete('expired');
      await tester.pumpAndSettle();
      expect(find.byType(TextField), findsOneWidget);
      await tester.enterText(find.byType(TextField), '000000');
      await tester.tap(find.text('Open'));
      await tester.pumpAndSettle();
      expect(vault.confirmedId, 'fresh');
      expect(vault.ready, isFalse);
      expect(find.textContaining('Invalid, expired'), findsOneWidget);
      expect(find.text('Set up a new code'), findsNothing);
      await tester.pumpWidget(const SizedBox());
    },
  );

  testWidgets('a locally available factor never needs the linked Mac', (
    tester,
  ) async {
    vault.canCreate = false;
    vault.enabled = true;
    await start(tester);
    expect(vault.preparations, 0);
    expect(vault.searches, 0);
    expect(find.text('6-digit code'), findsOneWidget);
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();
    expect(vault.ready, isFalse);
    expect(find.text('Verify my code'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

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

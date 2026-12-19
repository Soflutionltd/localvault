import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/account_totp_page.dart';
import 'package:mobile/screens/backup_setup_page.dart';
import 'package:mobile/screens/gate_screen.dart';
import 'package:mobile/screens/home_screen.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/src/rust/frb_generated.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:qr_flutter/qr_flutter.dart';

class _Vault implements RustLibApi {
  final List<String?> attempts = [];
  String? device;

  @override
  Future<bool> crateApiVaultVaultExists({required String path}) async => true;

  @override
  Future<bool> crateApiVaultHasRecoveryCodeOnDisk({required String path}) async => false;

  @override
  Future<void> crateApiVaultSetDeviceId({required String deviceId}) async {
    device = deviceId;
  }

  @override
  Future<MobileStatus> crateApiVaultUnlockOrCreate({
    required String path, required String password, required String deviceName,
    required bool create, String? totpCode,
  }) async {
    attempts.add(totpCode);
    if (!ready && totpCode != '012345') throw StateError(newDeviceNeedsTotp);
    return status;
  }

  bool enabled = false;
  bool canCreate = true;
  int setups = 0;
  int accountReads = 0;
  int recoveryCodes = 0;

  @override
  Future<String> crateApiVaultCreateRecoveryCode() async {
    recoveryCodes++;
    return 'fixture';
  }

  @override
  Future<List<MobileAccount>> crateApiVaultListAccounts() async {
    accountReads++;
    return accounts;
  }

  List<MobileAccount> accounts = [];
  String? restored;
  static const status = MobileStatus(
    unlocked: true, path: '', vaultCount: 0, itemCount: 0, hasRecoveryCode: false,
  );

  @override
  Future<MobileStatus> crateApiVaultSetActiveAccount({required String accountId}) async {
    restored = accountId;
    return status;
  }

  @override
  Future<List<MobileVault>> crateApiVaultListVaults() async => [];

  @override
  Future<MobileStatus> crateApiVaultCurrentStatus() async => existingRecovery
      ? const MobileStatus(unlocked: true, path: '', vaultCount: 0, itemCount: 0, hasRecoveryCode: true)
      : status;

  bool existingRecovery = false;

  @override
  Future<List<MobileItemSummary>> crateApiVaultListItems({
    String? vaultId, required String section,
  }) async => [];

  @override
  Future<BigInt> crateApiVaultSyncRevision() async => BigInt.zero;

  // Keep the background audit pending while the account changes.
  @override
  Future<MobileSecurityAudit> crateApiVaultSecurityAudit() => Completer<MobileSecurityAudit>().future;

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
    vault.attempts.clear();
    vault.device = null;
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
    vault.accountReads = 0;
    vault.recoveryCodes = 0;
    vault.existingRecovery = false;
    vault.restored = null;
    vault.accounts = [];
  });

  Future<void> start(WidgetTester tester) async {
    await tester.pumpWidget(
      const MaterialApp(home: AccountTotpPage(mandatory: true)),
    );
    await tester.pumpAndSettle();
  }

  for (final trusted in [true, false]) {
    testWidgets('biometric unlock respects device trust ($trusted)', (tester) async {
      vault.ready = trusted;
      var prompts = 0;
      var opened = 0;
      const storage = MethodChannel('plugins.it_nomads.com/flutter_secure_storage');
      const auth = MethodChannel('plugins.flutter.io/local_auth');
      final messenger = tester.binding.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(auth, (call) async {
        if (call.method == 'authenticate') prompts++;
        return call.method == 'isDeviceSupported' || call.method == 'authenticate';
      });
      messenger.setMockMethodCallHandler(storage, (call) async {
        if (call.method != 'read') return null;
        return switch (call.arguments['key']) {
          'localvault_master_secret_v1' => 'fixture',
          'localvault_device_id_v1' => 'a' * 64,
          _ => null,
        };
      });
      await tester.pumpWidget(MaterialApp(
        home: GateScreen(vaultPath: 'fixture', onUnlocked: () => opened++),
      ));
      await tester.pump();
      await tester.pump(const Duration(milliseconds: 150));
      await tester.pumpAndSettle();
      expect(prompts, 1);
      expect(vault.device, 'a' * 64);
      expect(vault.attempts, [null]);
      expect(find.byType(AlertDialog), findsNothing);
      if (!trusted) {
        expect(opened, 0);
        expect(find.byType(NewDeviceCodePage), findsOneWidget);
        await tester.enterText(find.byType(TextField), '012345');
        await tester.pumpAndSettle();
        expect(vault.attempts, [null, '012345']);
      }
      expect(opened, 1);
      expect(find.byType(NewDeviceCodePage), findsNothing);
      expect(vault.preparations, 0);
      expect(vault.searches, 0);
      await tester.pumpWidget(const SizedBox());
    });
  }

  testWidgets('new phone-only accounts present an authenticator key without a peer lookup', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(home: AccountTotpPage(mandatory: true, freshAccount: true)),
    );
    await tester.pumpAndSettle();
    expect(vault.searches, 0);
    expect(vault.setups, 1);
    expect(find.byType(QrImageView), findsOneWidget);
    await tester.scrollUntilVisible(find.text('Copy setup key'), 120);
    expect(find.text('Copy setup key'), findsOneWidget);
    expect(find.text('Back to recovery'), findsNothing);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('pending backup consent never replaces an existing factor', (tester) async {
    vault.enabled = true;
    vault.canCreate = false;
    await tester.pumpWidget(
      const MaterialApp(home: AccountTotpPage(mandatory: true, freshAccount: true)),
    );
    await tester.pumpAndSettle();
    expect(vault.setups, 0);
    expect(find.text('6-digit code'), findsOneWidget);
    await tester.pumpWidget(const SizedBox());
  });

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

  for (final scenario in ['existing', 'linked', 'created', 'enabled', 'later', 'resume', 'replace']) {
    testWidgets('backup setup after verification: $scenario', (tester) async {
      vault.ready = true;
      vault.enabled = true;
      vault.otherDevices = scenario == 'linked' ? 1 : 0;
      vault.existingRecovery = scenario == 'resume' || scenario == 'replace';
      vault.accounts = [
        const MobileAccount(
          id: 'primary', name: 'Demo', email: '', color: 'emerald',
          isPrimary: true, unlocked: true, active: true, vaultCount: 0, itemCount: 0,
        ),
      ];
      const storage = MethodChannel('plugins.it_nomads.com/flutter_secure_storage');
      String? pref = switch (scenario) {
        'linked' || 'created' || 'resume' || 'replace' => 'pending',
        'enabled' => '1',
        'later' => '0',
        _ => null,
      };
      tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(storage, (call) async {
        if (call.arguments['key'] != 'localvault_icloud_auto_backup_v1') return null;
        if (call.method == 'write') pref = call.arguments['value'] as String;
        return call.method == 'read' ? pref : null;
      });
      await tester.pumpWidget(MaterialApp(home: HomeScreen(onLocked: () => fail('unexpected lock'))));
      await tester.pumpAndSettle();
      expect(find.byType(AlertDialog), findsNothing);
      if (vault.existingRecovery) {
        expect(find.byType(ResumeRecoveryPage), findsOneWidget);
        expect(vault.recoveryCodes, 0);
        await tester.tap(find.text(scenario == 'replace' ? 'Replace my code' : 'I saved my code'));
        await tester.pumpAndSettle();
      }
      final needsCode = scenario == 'created' || scenario == 'replace';
      if (needsCode) {
        expect(find.byType(RecoveryCodePage), findsOneWidget);
        await tester.tap(find.text('I saved my code'));
        await tester.pumpAndSettle();
      }
      if (needsCode || scenario == 'resume') {
        expect(pref, '0');
        expect(find.byType(BackupSetupPage), findsOneWidget);
        await tester.tap(find.text('Not now'));
        await tester.pumpAndSettle();
      }
      expect(vault.recoveryCodes, needsCode ? 1 : 0);
      expect(find.byType(RecoveryCodePage), findsNothing);
      expect(find.byType(BackupSetupPage), findsNothing);
      expect(pref, scenario == 'existing' ? null : scenario == 'enabled' ? '1' : '0');
      expect(vault.accountReads, greaterThan(0));
      await tester.pumpWidget(const SizedBox());
    });
  }

  testWidgets('verification gates account loading and never assumes the Mac is locked', (tester) async {
    vault.canCreate = false;
    const storage = MethodChannel('plugins.it_nomads.com/flutter_secure_storage');
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(storage, (call) async => null);
    await tester.pumpWidget(MaterialApp(home: HomeScreen(onLocked: () {})));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 500));
    await tester.pump();
    expect(find.byType(AccountTotpPage), findsOneWidget);
    expect(find.textContaining('No response.'), findsOneWidget);
    expect(find.textContaining('Unlock LocalVault on your Mac'), findsNothing);
    expect(vault.accountReads, 0);
    expect(vault.setups, 0);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('cancelling an unlock rechecks the previous account before showing items', (tester) async {
    vault.enabled = true;
    vault.ready = true;
    vault.canCreate = false;
    vault.accounts = [
      for (final primary in [true, false])
        MobileAccount(
          id: primary ? 'primary' : 'secondary', name: primary ? 'Demo' : 'Other',
          email: '', color: 'emerald', isPrimary: primary, unlocked: primary,
          active: primary, vaultCount: 0, itemCount: 0,
        ),
    ];
    const storage = MethodChannel('plugins.it_nomads.com/flutter_secure_storage');
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(storage, (call) async => null);
    var locked = false;
    await tester.pumpWidget(MaterialApp(home: HomeScreen(onLocked: () => locked = true)));
    await tester.pumpAndSettle();
    final other = find.widgetWithText(ChoiceChip, 'Other');
    await tester.ensureVisible(other);
    await tester.pumpAndSettle();
    await tester.tap(other);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    expect(find.text('Déverrouiller Other'), findsOneWidget);
    expect(other, findsNothing);
    vault.ready = false;
    await tester.tap(find.text('Annuler'));
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 400));
    expect(vault.restored, 'primary');
    expect(locked, isTrue);
    expect(other, findsNothing);
    await tester.pumpWidget(const SizedBox());
  });

  testWidgets('an already verified device opens locally even with other devices', (tester) async {
    vault.canCreate = false;
    vault.enabled = true;
    vault.ready = true;
    vault.otherDevices = 2;
    await tester.pumpWidget(const MaterialApp(home: SizedBox()));
    final navigator = tester.state<NavigatorState>(find.byType(Navigator));
    final verified = navigator.push<bool>(
      MaterialPageRoute(builder: (_) => const AccountTotpPage(mandatory: true)),
    );
    await tester.pumpAndSettle();
    expect(find.byType(AccountTotpPage), findsNothing);
    expect(find.byType(NewDeviceCodePage), findsNothing);
    expect(await verified, isTrue);
    expect(vault.preparations, 0);
    expect(vault.searches, 0);
  });

  testWidgets('a local factor with peers prompts for a code without any network wait', (tester) async {
    vault.enabled = true;
    vault.canCreate = false;
    vault.otherDevices = 2;
    await start(tester);
    expect(find.text('6-digit code'), findsOneWidget);
    expect(vault.searches, 0);
    expect(vault.preparations, 0);
    await tester.pumpWidget(const SizedBox());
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
    expect(find.byType(AlertDialog), findsNothing);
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
      expect(find.byType(AlertDialog), findsNothing);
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

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:integration_test/integration_test.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/src/rust/frb_generated.dart';

void main() {
  IntegrationTestWidgetsFlutterBinding.ensureInitialized();
  setUpAll(() async => await RustLib.init());

  testWidgets('Rust password generator works via FFI', (
    WidgetTester tester,
  ) async {
    final password = await generatePassword(
      length: BigInt.from(24),
      digits: true,
      symbols: true,
    );
    expect(password.length, 24);
  });

  testWidgets('A local vault survives lock and reopen through Rust FFI', (
    _,
  ) async {
    await setDeviceId(deviceId: 'localvault-simulator-test-device');
    final directory = await Directory.systemTemp.createTemp('vault-ffi-');
    final path = '${directory.path}/sample.vault';
    addTearDown(() async {
      await lockVault();
      await directory.delete(recursive: true);
    });
    final password = await generatePassword(
      length: BigInt.from(32),
      digits: true,
      symbols: true,
    );
    await unlockOrCreate(
      path: path,
      password: password,
      deviceName: 'Test device',
      create: true,
    );
    final id = await createVault(name: 'Test vault');
    await setVaultIcon(vaultId: id, slug: 'rocket');
    await lockVault();
    await unlockOrCreate(
      path: path,
      password: password,
      deviceName: 'Test device',
      create: false,
    );
    final vault = (await listVaults()).singleWhere((entry) => entry.id == id);
    expect(vault.name, 'Test vault');
    expect(vault.iconSlug, 'rocket');
  });

  for (final secondary in [false, true]) {
    final account = secondary ? 'secondary' : 'primary';
    testWidgets('A new phone needs a fresh code for the $account account', (
      _,
    ) async {
      await setDeviceId(deviceId: 'localvault-initial-test-device');
      final directory = await Directory.systemTemp.createTemp('vault-totp-');
      final path = '${directory.path}/sample.vault';
      addTearDown(() async {
        await lockVault();
        await directory.delete(recursive: true);
      });
      final password = await generatePassword(
        length: BigInt.from(32),
        digits: true,
        symbols: true,
      );
      Future<MobileStatus> open({bool create = false, String? code}) =>
          unlockOrCreate(
            path: path,
            password: password,
            deviceName: 'Test device',
            create: create,
            totpCode: code,
          );
      await open(create: true);
      final extra = secondary
          ? await createSecondaryAccount(
              name: 'Test account',
              email: 'test@example.com',
              color: 'blue',
              password: password,
              deviceName: 'Test device',
            )
          : null;
      Future<bool> unlock({String? code}) async {
        if (extra == null) return (await open(code: code)).unlocked;
        return (await unlockSecondaryAccount(
          accountId: extra.id,
          password: password,
          deviceName: 'Test device',
          totpCode: code,
        )).unlocked;
      }

      final setup = await beginAccountTotp();
      final authenticator = await saveItem(
        vaultId: (await listVaults()).first.id,
        draft: MobileItemDraft(
          kind: 'login',
          title: 'Temporary test authenticator',
          urls: const [],
          username: '',
          password: '',
          totpUri: setup.otpauthUri,
          notes: '',
          customFields: const [],
          tags: const [],
          favorite: false,
        ),
      );
      final initial = await getTotp(itemId: authenticator);
      await enableAccountTotp(
        currentPassword: password,
        secret: setup.secret,
        code: initial.code,
      );
      await Future<void>.delayed(
        Duration(seconds: initial.secondsRemaining.toInt() + 1),
      );
      final fresh = await getTotp(itemId: authenticator);
      await lockVault();
      await setDeviceId(deviceId: 'localvault-new-test-device');
      await expectLater(
        unlock(),
        throwsA(
          predicate((e) => e.toString().contains('NEW_DEVICE_NEEDS_TOTP')),
        ),
      );
      expect(await isUnlocked(), isFalse);
      await expectLater(
        unlock(code: initial.code),
        throwsA(predicate((e) => e.toString().contains('Code 2FA incorrect'))),
      );
      expect(await isUnlocked(), isFalse);
      expect(await unlock(code: fresh.code), isTrue);
      await lockVault();
      expect(await unlock(), isTrue);
    });
  }
}

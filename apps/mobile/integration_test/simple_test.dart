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
}

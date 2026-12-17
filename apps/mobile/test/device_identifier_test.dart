import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:mobile/services/biometric_store.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  const channel = MethodChannel('plugins.it_nomads.com/flutter_secure_storage');
  const key = 'localvault_device_id_v1';
  final kept = <String, String>{};
  final calls = <String>[];
  Object? Function(MethodCall call)? override;

  setUp(() {
    kept.clear();
    calls.clear();
    override = null;
    BiometricStore.forgetDeviceIdentifierForTest();
    TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger.setMockMethodCallHandler(channel, (call) async {
      calls.add(call.method);
      final forced = override?.call(call);
      if (forced != null) return forced == #absent ? null : forced;
      final arguments = (call.arguments as Map).cast<String, Object?>();
      switch (call.method) {
        case 'read':
          return kept[arguments['key']];
        case 'containsKey':
          return kept.containsKey(arguments['key']);
        case 'write':
          kept[arguments['key']! as String] = arguments['value']! as String;
          return null;
        case 'delete':
          kept.remove(arguments['key']);
          return null;
      }
      return null;
    });
  });

  test('linking and restoring clear only an unfinished creation step', () async {
    await BiometricStore.finishPendingBackupSetup();
    expect(await BiometricStore.readIcloudAutoBackup(), isNull);
    expect(calls, isNot(contains('write')));

    await BiometricStore.startBackupSetup();
    await BiometricStore.finishPendingBackupSetup();
    expect(await BiometricStore.backupSetupPending(), isFalse);
    expect(await BiometricStore.readIcloudAutoBackup(), isFalse);

    for (final chosen in [true, false]) {
      await BiometricStore.saveIcloudAutoBackup(chosen);
      calls.clear();
      await BiometricStore.finishPendingBackupSetup();
      expect(calls, isNot(contains('write')));
      expect(await BiometricStore.readIcloudAutoBackup(), chosen);
    }
  });

  test('iCloud choices and snapshot rotation are independent for each account', () async {
    const second = 'acc-0123-abcd';
    await BiometricStore.startBackupSetup();
    expect(await BiometricStore.backupSetupPending(), isTrue);
    await BiometricStore.saveIcloudAutoBackup(true);
    expect(await BiometricStore.backupSetupPending(), isFalse);
    expect(await BiometricStore.readIcloudAutoBackup(accountId: second), isNull);
    await BiometricStore.saveIcloudAutoBackup(false, accountId: second);
    expect(await BiometricStore.readIcloudAutoBackup(), isTrue);
    expect(await BiometricStore.readIcloudAutoBackup(accountId: second), isFalse);
    expect(ICloudBackupBridge.accountPath('/root', 'primary'), '/root');
    expect(ICloudBackupBridge.accountPath('/root', second), '/root/accounts/$second');
    expect(() => ICloudBackupBridge.accountPath('/root', '../other'), throwsStateError);
  });

  test('a phone gets one identifier, written once and read back afterwards', () async {
    final first = await BiometricStore.deviceIdentifier();
    expect(first.length, 64);
    BiometricStore.forgetDeviceIdentifierForTest();
    expect(await BiometricStore.deviceIdentifier(), first);
    expect(calls.where((method) => method == 'write').length, 1);
  });

  test('a keychain that cannot be read leaves the identifier alone', () async {
    kept[key] = 'a' * 64;
    override = (call) => call.method == 'read' ? throw PlatformException(code: '-25308') : null;
    await expectLater(BiometricStore.deviceIdentifier(), throwsA(isA<PlatformException>()));
    expect(kept[key], 'a' * 64);
    expect(calls, isNot(contains('write')));
    expect(calls, isNot(contains('delete')));
  });

  test('an identifier that exists but reads as absent is never replaced', () async {
    kept[key] = 'b' * 64;
    override = (call) => call.method == 'read' ? #absent : null;
    await expectLater(BiometricStore.deviceIdentifier(), throwsStateError);
    expect(kept[key], 'b' * 64);
    expect(calls, isNot(contains('write')));
    expect(calls, isNot(contains('delete')));
  });

  test('a first write that fails deletes nothing', () async {
    override = (call) => call.method == 'write' ? throw PlatformException(code: '-25299') : null;
    await expectLater(BiometricStore.deviceIdentifier(), throwsA(isA<PlatformException>()));
    expect(calls, isNot(contains('delete')));
  });

  test('simultaneous unlocks enroll one persistent identifier', () async {
    final ids = await Future.wait(List.generate(3, (_) => BiometricStore.deviceIdentifier()));
    expect(ids.toSet(), hasLength(1));
    expect(kept[key], ids.first);
    expect(calls.where((method) => method == 'write'), hasLength(1));
  });

  test('a lost first write cannot enroll temporary device trust', () async {
    override = (call) => call.method == 'write' ? #absent : null;
    await expectLater(BiometricStore.deviceIdentifier(), throwsStateError);
    override = null;
    expect(await BiometricStore.deviceIdentifier(), kept[key]);
  });
}

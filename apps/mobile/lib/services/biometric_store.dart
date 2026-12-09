import 'dart:io';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:local_auth/local_auth.dart';
import 'package:path_provider/path_provider.dart';

class BiometricStore {
  static const _masterKey = 'localvault_master_secret_v1';
  static const _storage = FlutterSecureStorage();
  static final _auth = LocalAuthentication();

  static Future<String> defaultVaultPath() async {
    final dir = await getApplicationDocumentsDirectory();
    return '${dir.path}/localvault/vault.db';
  }

  static String deviceDisplayName() {
    if (Platform.isIOS) return 'iPhone LocalVault';
    if (Platform.isAndroid) return 'Android LocalVault';
    return 'Mobile LocalVault';
  }

  static Future<bool> canUseBiometrics() async {
    try {
      final supported = await _auth.isDeviceSupported();
      final canCheck = await _auth.canCheckBiometrics;
      return supported && canCheck;
    } catch (_) {
      return false;
    }
  }

  static Future<bool> hasSavedSecret() async {
    try {
      final val = await _storage.read(key: _masterKey);
      return val != null && val.isNotEmpty;
    } catch (_) {
      return false;
    }
  }

  static Future<void> saveSecret(String password) async {
    await _storage.write(key: _masterKey, value: password);
  }

  static Future<void> clearSecret() async {
    await _storage.delete(key: _masterKey);
  }

  static Future<String?> authenticateAndReadSecret() async {
    final authenticated = await _auth.authenticate(
      localizedReason: 'Déverrouillez votre coffre LocalVault',
      biometricOnly: false,
      persistAcrossBackgrounding: true,
    );
    if (!authenticated) return null;
    return _storage.read(key: _masterKey);
  }
}

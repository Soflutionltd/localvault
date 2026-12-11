import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:local_auth/local_auth.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:path_provider/path_provider.dart';

enum LockPolicy {
  balanced, // Auto-lock after 10 minutes in background
  strict, // Auto-lock immediately when leaving the app
}

enum BiometricAuthOutcome {
  success,
  canceled,
  transient,
  noSavedSecret,
  unavailable,
  failed,
}

class BiometricAuthResult {
  final BiometricAuthOutcome outcome;
  final String? secret;
  final String? message;

  const BiometricAuthResult._({
    required this.outcome,
    this.secret,
    this.message,
  });

  const BiometricAuthResult.success(String secret)
      : this._(outcome: BiometricAuthOutcome.success, secret: secret);

  const BiometricAuthResult.canceled() : this._(outcome: BiometricAuthOutcome.canceled);

  const BiometricAuthResult.transient([String? message])
      : this._(outcome: BiometricAuthOutcome.transient, message: message);

  const BiometricAuthResult.noSavedSecret()
      : this._(outcome: BiometricAuthOutcome.noSavedSecret);

  const BiometricAuthResult.unavailable(String message)
      : this._(outcome: BiometricAuthOutcome.unavailable, message: message);

  const BiometricAuthResult.failed(String message)
      : this._(outcome: BiometricAuthOutcome.failed, message: message);
}

class BiometricStore {
  static const _masterKey = 'localvault_master_secret_v1';
  static const _biometricEnabledKey = 'localvault_biometric_enabled_v1';
  static const _lockPolicyKey = 'localvault_lock_policy_v1';
  static const _setupDoneKey = 'localvault_post_setup_done_v1';
  static const _icloudAutoBackupKey = 'localvault_icloud_auto_backup_v1';
  static const _showWebsiteIconsKey = 'localvault_show_website_icons_v1';
  static const _hibpEnabledKey = 'localvault_hibp_enabled_v1';
  static const _autoClearClipboardKey = 'localvault_auto_clear_clipboard_v1';
  static const _defaultVaultIdKey = 'localvault_default_vault_id_v1';
  static const _storage = FlutterSecureStorage(
    iOptions: IOSOptions(accessibility: KeychainAccessibility.unlocked_this_device),
  );
  static final _auth = LocalAuthentication();
  static String? lastStorageError;

  static Future<void> _writeSafely(String key, String value) async {
    try {
      await _storage.write(key: key, value: value);
      lastStorageError = null;
    } on PlatformException {
      // Clear any stale Keychain item from a previous accessibility attribute before retrying.
      try {
        await _storage.delete(key: key);
      } catch (_) {}
      try {
        await _storage.write(key: key, value: value);
        lastStorageError = null;
      } on PlatformException catch (err) {
        lastStorageError = '${err.code}: ${err.message ?? 'écriture trousseau impossible'}';
        rethrow;
      }
    }
  }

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
      return await _auth.isDeviceSupported();
    } catch (_) {
      return false;
    }
  }

  static Future<String> biometricLabel() async {
    if (!Platform.isIOS) return 'Biométrie';
    try {
      final types = await _auth.getAvailableBiometrics();
      if (types.contains(BiometricType.face)) return 'Face ID';
      if (types.contains(BiometricType.fingerprint)) return 'Touch ID';
    } catch (_) {}
    return 'Face ID';
  }

  /// Returns `null` when the user has not explicitly opted out (default = enabled on supported devices).
  static Future<bool?> readBiometricPreference() async {
    try {
      final raw = await _storage.read(key: _biometricEnabledKey);
      if (raw == '1') return true;
      if (raw == '0') return false;
      return null;
    } catch (_) {
      return null;
    }
  }

  static Future<void> saveBiometricPreference(bool enabled) async {
    await _writeSafely(_biometricEnabledKey, enabled ? '1' : '0');
  }

  static Future<bool> hasSavedSecret() async {
    try {
      final val = await _storage.read(key: _masterKey);
      lastStorageError = null;
      return val != null && val.isNotEmpty;
    } on PlatformException catch (err) {
      lastStorageError = '${err.code}: ${err.message ?? 'lecture trousseau impossible'}';
      return false;
    } catch (_) {
      return false;
    }
  }

  static Future<void> saveSecret(String password) async {
    await _writeSafely(_masterKey, password);
    await _writeSafely(_biometricEnabledKey, '1');
  }

  static Future<void> clearSecret({bool disablePreference = false}) async {
    await _storage.delete(key: _masterKey);
    if (disablePreference) {
      await _writeSafely(_biometricEnabledKey, '0');
    }
  }

  static Future<BiometricAuthResult> authenticateAndReadSecret() async {
    try {
      final authenticated = await _auth.authenticate(
        localizedReason: 'Déverrouillez votre coffre LocalVault',
        biometricOnly: false,
        persistAcrossBackgrounding: false,
      );
      if (!authenticated) {
        return const BiometricAuthResult.canceled();
      }
      final secret = await _storage.read(key: _masterKey);
      if (secret == null || secret.isEmpty) {
        return const BiometricAuthResult.noSavedSecret();
      }
      return BiometricAuthResult.success(secret);
    } on LocalAuthException catch (err) {
      switch (err.code) {
        case LocalAuthExceptionCode.userCanceled:
        case LocalAuthExceptionCode.userRequestedFallback:
          return const BiometricAuthResult.canceled();
        case LocalAuthExceptionCode.systemCanceled:
        case LocalAuthExceptionCode.uiUnavailable:
        case LocalAuthExceptionCode.authInProgress:
        case LocalAuthExceptionCode.timeout:
          return BiometricAuthResult.transient(
            err.description ?? 'Authentification interrompue. Réessayez.',
          );
        case LocalAuthExceptionCode.biometricLockout:
        case LocalAuthExceptionCode.temporaryLockout:
          return const BiometricAuthResult.unavailable(
            'Face ID est temporairement verrouillé. Utilisez votre code iPhone ou votre mot de passe maître.',
          );
        case LocalAuthExceptionCode.noBiometricHardware:
        case LocalAuthExceptionCode.noBiometricsEnrolled:
        case LocalAuthExceptionCode.noCredentialsSet:
        case LocalAuthExceptionCode.biometricHardwareTemporarilyUnavailable:
          return const BiometricAuthResult.unavailable(
            'Face ID n\'est pas autorisé ou configuré pour LocalVault. Vérifiez Réglages iOS > LocalVault.',
          );
        case LocalAuthExceptionCode.deviceError:
        case LocalAuthExceptionCode.unknownError:
          return BiometricAuthResult.failed(
            'Échec Face ID : ${err.description ?? err.code.name}',
          );
      }
    } on PlatformException catch (err) {
      return BiometricAuthResult.failed(
        'Erreur trousseau iOS (${err.code}) : ${err.message ?? 'lecture impossible'}',
      );
    }
  }

  static Future<LockPolicy> readLockPolicy() async {
    try {
      final raw = await _storage.read(key: _lockPolicyKey);
      return raw == 'strict' ? LockPolicy.strict : LockPolicy.balanced;
    } catch (_) {
      return LockPolicy.balanced;
    }
  }

  static Future<void> saveLockPolicy(LockPolicy policy) async {
    await _writeSafely(
      _lockPolicyKey,
      policy == LockPolicy.strict ? 'strict' : 'balanced',
    );
  }

  static Future<bool> readShowWebsiteIcons() async {
    try {
      final raw = await _storage.read(key: _showWebsiteIconsKey);
      if (raw == '0') return false;
      return true;
    } catch (_) {
      return true;
    }
  }

  static Future<void> saveShowWebsiteIcons(bool enabled) async {
    await _writeSafely(_showWebsiteIconsKey, enabled ? '1' : '0');
  }

  static Future<bool> readHibpEnabled() async {
    try {
      return await _storage.read(key: _hibpEnabledKey) == '1';
    } catch (_) {
      return false;
    }
  }

  static Future<void> saveHibpEnabled(bool enabled) async {
    await _writeSafely(_hibpEnabledKey, enabled ? '1' : '0');
  }

  static Future<bool> readAutoClearClipboard() async {
    try {
      final raw = await _storage.read(key: _autoClearClipboardKey);
      if (raw == '0') return false;
      return true;
    } catch (_) {
      return true;
    }
  }

  static Future<void> saveAutoClearClipboard(bool enabled) async {
    await _writeSafely(_autoClearClipboardKey, enabled ? '1' : '0');
  }

  static Future<String?> readDefaultVaultId() async {
    try {
      final raw = await _storage.read(key: _defaultVaultIdKey);
      if (raw == null || raw.trim().isEmpty) return null;
      return raw.trim();
    } catch (_) {
      return null;
    }
  }

  static Future<void> saveDefaultVaultId(String? vaultId) async {
    if (vaultId == null || vaultId.trim().isEmpty) {
      try {
        await _storage.delete(key: _defaultVaultIdKey);
      } catch (_) {}
      return;
    }
    await _writeSafely(_defaultVaultIdKey, vaultId.trim());
  }

  static Timer? _clipboardClearTimer;

  /// Copies a secret to the clipboard and clears it after 90 seconds if enabled and unchanged.
  static Future<void> copySecretWithAutoClear(String value) async {
    await Clipboard.setData(ClipboardData(text: value));
    _clipboardClearTimer?.cancel();
    final shouldClear = await readAutoClearClipboard();
    if (!shouldClear) return;
    _clipboardClearTimer = Timer(const Duration(seconds: 90), () async {
      try {
        final current = await Clipboard.getData(Clipboard.kTextPlain);
        if (current?.text == value) {
          await Clipboard.setData(const ClipboardData(text: ''));
        }
      } catch (_) {}
    });
  }

  static Future<bool> isPostSetupDone() async {
    try {
      return await _storage.read(key: _setupDoneKey) == '1';
    } catch (_) {
      return false;
    }
  }

  static Future<void> markPostSetupDone() async {
    await _writeSafely(_setupDoneKey, '1');
  }

  /// Returns `null` if the user has not explicitly chosen yet (default = auto-enable when iCloud is ready).
  static Future<bool?> readIcloudAutoBackup() async {
    try {
      final raw = await _storage.read(key: _icloudAutoBackupKey);
      if (raw == '1') return true;
      if (raw == '0') return false;
      return null;
    } catch (_) {
      return null;
    }
  }

  static Future<void> saveIcloudAutoBackup(bool enabled) async {
    await _writeSafely(_icloudAutoBackupKey, enabled ? '1' : '0');
  }

  static String _accountSecretKey(String accountId) => 'localvault_account_secret_v1_$accountId';

  static Future<void> saveAccountSecret(String accountId, String password) async {
    if (accountId.isEmpty || accountId == 'primary') {
      await saveSecret(password);
      return;
    }
    await _writeSafely(_accountSecretKey(accountId), password);
  }

  static Future<String?> readAccountSecret(String accountId) async {
    if (accountId.isEmpty || accountId == 'primary') {
      try {
        return await _storage.read(key: _masterKey);
      } catch (_) {
        return null;
      }
    }
    try {
      final raw = await _storage.read(key: _accountSecretKey(accountId));
      return (raw != null && raw.isNotEmpty) ? raw : null;
    } catch (_) {
      return null;
    }
  }

  static Future<void> clearAccountSecret(String accountId) async {
    if (accountId.isEmpty || accountId == 'primary') return;
    try {
      await _storage.delete(key: _accountSecretKey(accountId));
    } catch (_) {}
  }
}

class ICloudBackupBridge {
  static const MethodChannel _channel = MethodChannel('com.soflution.localvault/icloud');

  static Future<String?> getContainerPath() async {
    if (!Platform.isIOS) return null;
    try {
      final path = await _channel.invokeMethod<String>('getContainerPath');
      if (path == null || path.trim().isEmpty) return null;
      return path.trim();
    } catch (_) {
      return null;
    }
  }
}

class AutofillBridge {
  static const MethodChannel _channel = MethodChannel('com.soflution.localvault/autofill');

  static Future<bool> isSupported() async => Platform.isIOS;

  static Future<bool> isEnabled() async {
    if (!Platform.isIOS) return false;
    try {
      final res = await _channel.invokeMethod<bool>('isEnabled');
      return res ?? false;
    } catch (_) {
      return false;
    }
  }

  static Future<int> syncFromVault() async {
    if (!Platform.isIOS) return 0;
    try {
      // First import any passkeys newly registered via the iOS Credential Provider Extension
      final pendingCxf = await _channel.invokeMethod<String>('peekPendingPasskeysCxf');
      if (pendingCxf != null && pendingCxf.isNotEmpty) {
        await importCxfJson(jsonPayload: pendingCxf);
        await _channel.invokeMethod<void>('clearPendingPasskeys');
      }

      final entries = await listAutofillEntries();
      final items = await listItems(vaultId: null, section: 'all');
      final metaById = <String, MobileItemSummary>{
        for (final it in items) it.id: it,
      };
      final payload = entries
          .map((e) {
            final meta = metaById[e.id];
            return {
              'id': e.id,
              'title': e.title,
              'domain': e.domain,
              'username': e.username,
              'password': e.password,
              if (e.totpUri != null) 'totp_secret': e.totpUri,
              if (meta != null) 'favorite': meta.favorite,
              if (meta != null) 'updated_ms': meta.updatedMs.toInt(),
            };
          })
          .toList();
      final count = await _channel.invokeMethod<int>('syncEntries', {'entries': payload});

      final passkeys = await listAutofillPasskeys();
      final passkeyPayload = passkeys
          .map((pk) => {
                'item_id': pk.itemId,
                'title': pk.title,
                'credential_id': pk.credentialId,
                'rp_id': pk.rpId,
                'rp_name': pk.rpName,
                'user_name': pk.userName,
                'user_display_name': pk.userDisplayName,
                'user_handle_b64': pk.userHandleB64,
                'private_key_pkcs8_b64': pk.privateKeyPkcs8B64,
                'sign_count': pk.signCount,
              })
          .toList();
      await _channel.invokeMethod<int>('syncPasskeys', {'passkeys': passkeyPayload});

      final profiles = await listAutofillProfiles();
      final profilePayload = profiles
          .map((p) => {
                'id': p.id,
                'kind': p.kind,
                'title': p.title,
                'subtitle': p.subtitle,
                'brand': p.brand,
                'last4': p.last4,
                'custom_fields': p.customFields
                    .map((f) => {
                          'name': f.name,
                          'value': f.value,
                          'kind': f.kind,
                          'section': f.section,
                        })
                    .toList(),
              })
          .toList();
      await _channel.invokeMethod<int>('syncProfiles', {'profiles': profilePayload});
      return count ?? entries.length;
    } catch (_) {
      return 0;
    }
  }

  static Future<void> clearIndex() async {
    if (!Platform.isIOS) return;
    try {
      await _channel.invokeMethod<void>('clearEntries');
    } catch (_) {}
  }

  static Future<bool> requestEnable() async {
    if (!Platform.isIOS) return false;
    try {
      final enabled = await _channel.invokeMethod<bool>('requestEnable');
      return enabled ?? false;
    } catch (_) {
      return false;
    }
  }

  static Future<void> openSystemSettings() async {
    if (!Platform.isIOS) return;
    try {
      await _channel.invokeMethod<void>('openSettings');
    } catch (_) {}
  }
}

class CredentialExchangeBridge {
  static const MethodChannel _channel =
      MethodChannel('com.soflution.localvault/credential_exchange');

  static void setHandlers({
    required Future<void> Function() onReady,
    required void Function(String message) onError,
  }) {
    if (!Platform.isIOS) return;
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'onCredentialExchangeReady') {
        await onReady();
      } else if (call.method == 'onCredentialExchangeError') {
        final msg = (call.arguments as String?) ?? 'Erreur Credential Exchange';
        onError(msg);
      }
    });
  }

  static void clearHandlers() {
    if (!Platform.isIOS) return;
    _channel.setMethodCallHandler(null);
  }

  static Future<String?> peekPendingPayload() async {
    if (!Platform.isIOS) return null;
    try {
      return await _channel.invokeMethod<String>('peekPendingPayload');
    } catch (_) {
      return null;
    }
  }

  static Future<void> ackPendingPayload() async {
    if (!Platform.isIOS) return;
    try {
      await _channel.invokeMethod<void>('ackPendingPayload');
    } catch (_) {}
  }

  static Future<String?> consumeLastError() async {
    if (!Platform.isIOS) return null;
    try {
      return await _channel.invokeMethod<String>('consumeLastError');
    } catch (_) {
      return null;
    }
  }

  static Future<bool> canExport() async {
    if (!Platform.isIOS) return false;
    try {
      final supported = await _channel.invokeMethod<bool>('canExport');
      return supported ?? false;
    } catch (_) {
      return false;
    }
  }

  static Future<bool> exportCxfPayload(String cxfJson) async {
    if (!Platform.isIOS) {
      throw PlatformException(
        code: 'UNSUPPORTED_OS',
        message: 'Le transfert direct entre apps est disponible sur iOS 26+.',
      );
    }
    final res = await _channel.invokeMethod<bool>(
      'exportCxfPayload',
      {'json': cxfJson},
    );
    return res ?? false;
  }
}

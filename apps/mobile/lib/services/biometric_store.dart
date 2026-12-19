import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:local_auth/local_auth.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:path_provider/path_provider.dart';

enum ItemSortMode {
  titleAsc,
  titleDesc,
  updatedDesc,
  mostUsed,
  recentlyUsed,
}

/// Reference to a field pinned on the Home screen. Never stores secret values outside the encrypted vault.
class PinnedFieldRef {
  final String itemId;
  final String fieldKey; // 'username' | 'password' | 'url:0' | 'custom:<name>' | 'custom-slot:…'
  final String fieldLabel;
  final bool secret;

  const PinnedFieldRef({
    required this.itemId,
    required this.fieldKey,
    required this.fieldLabel,
    required this.secret,
  });

  // Use stored order, independent of presentation. A legacy name-only pin must
  // stop matching if the name becomes ambiguous. Never store the field value.
  static List<String> customKeys(List<MobileCustomField> fields) {
    final counts = <String, int>{};
    final seen = <String, int>{};
    for (final field in fields) {
      counts[field.name] = (counts[field.name] ?? 0) + 1;
    }
    return fields.map((field) {
      final name = field.name;
      final count = counts[name]!;
      if (count == 1 && name.isNotEmpty) return 'custom:$name';
      final position = seen[name] = (seen[name] ?? 0) + 1;
      return 'custom-slot:${jsonEncode([count, position, field.kind, name])}';
    }).toList(growable: false);
  }

  Map<String, dynamic> toJson() => {
        'itemId': itemId,
        'fieldKey': fieldKey,
        'fieldLabel': fieldLabel,
        'secret': secret,
      };

  static PinnedFieldRef? fromJson(dynamic raw) {
    if (raw is! Map) return null;
    final itemId = raw['itemId']?.toString() ?? '';
    final fieldKey = raw['fieldKey']?.toString() ?? '';
    final fieldLabel = raw['fieldLabel']?.toString() ?? '';
    if (itemId.isEmpty || fieldKey.isEmpty) return null;
    return PinnedFieldRef(
      itemId: itemId,
      fieldKey: fieldKey,
      fieldLabel: fieldLabel.isEmpty ? fieldKey : fieldLabel,
      secret: raw['secret'] == true,
    );
  }
}

class VaultCustomMeta {
  final String iconKey;
  final String description;

  const VaultCustomMeta({this.iconKey = '', this.description = ''});

  Map<String, dynamic> toJson() => {
        'iconKey': iconKey,
        'description': description,
      };

  static VaultCustomMeta fromJson(dynamic raw) {
    if (raw is! Map) return const VaultCustomMeta();
    return VaultCustomMeta(
      iconKey: raw['iconKey']?.toString() ?? '',
      description: raw['description']?.toString() ?? '',
    );
  }
}

class ItemUsageStats {
  final int count;
  final int lastUsedMs;

  const ItemUsageStats({required this.count, required this.lastUsedMs});
}

class LastAccountDisplay {
  final String name;
  final String email;
  final String color;

  const LastAccountDisplay({
    required this.name,
    required this.email,
    required this.color,
  });
}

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
  static const _pinnedFieldsKey = 'localvault_pinned_fields_v1';
  static const _vaultMetaKey = 'localvault_vault_meta_v1';
  static const _itemSortKey = 'localvault_item_sort_v1';
  static const _itemUsageKey = 'localvault_item_usage_v1';
  static const _lastAccountKey = 'localvault_last_account_display_v1';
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

  static const _deviceIdKey = 'localvault_device_id_v1';
  static String? _deviceId;
  static Future<String>? _deviceIdRead;

  /// A random identifier for this phone, kept in its keychain for this device only: a vault
  /// copied to another phone does not find it, and the account's 2FA code is asked there.
  ///
  /// It is written once and never replaced: a keychain that cannot be read for now (phone
  /// locked, app started in the background after an update) throws, so the phone is not taken
  /// for a new one and asked the 2FA code again.
  static Future<String> deviceIdentifier() async {
    final cached = _deviceId;
    if (cached != null) return cached;
    // Concurrent unlocks must never enroll different identifiers.
    return _deviceIdRead ??= _loadDeviceIdentifier().whenComplete(() => _deviceIdRead = null);
  }

  static Future<String> _loadDeviceIdentifier() async {
    final existing = await _storage.read(key: _deviceIdKey);
    if (existing != null && existing.length >= 32) return _deviceId = existing;
    final keychainReady = !Platform.isIOS || await _storage.isCupertinoProtectedDataAvailable() != false;
    if (!keychainReady || await _storage.containsKey(key: _deviceIdKey)) {
      throw StateError("Identifiant d'appareil illisible pour le moment : déverrouillez le téléphone puis réessayez.");
    }
    final random = Random.secure();
    final fresh = List<int>.generate(32, (_) => random.nextInt(256))
        .map((byte) => byte.toRadixString(16).padLeft(2, '0'))
        .join();
    // A plain write: `_writeSafely` deletes before it retries, which would erase an identifier
    // that exists but could not be read.
    await _storage.write(key: _deviceIdKey, value: fresh);
    if (await _storage.read(key: _deviceIdKey) != fresh) {
      throw StateError('DEVICE_ID_UNAVAILABLE');
    }
    return _deviceId = fresh;
  }

  @visibleForTesting
  static void forgetDeviceIdentifierForTest() => _deviceId = null;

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

  /// Face ID, Touch ID or the device passcode, to confirm the person holding the phone.
  /// [PresenceCheck.unavailable] when the phone has none of them: the app then asks the
  /// master password instead.
  static Future<PresenceCheck> confirmPresence(String reason) async {
    try {
      final confirmed = await _auth.authenticate(
        localizedReason: reason,
        biometricOnly: false,
        persistAcrossBackgrounding: false,
      );
      return confirmed ? PresenceCheck.confirmed : PresenceCheck.canceled;
    } on LocalAuthException catch (err) {
      switch (err.code) {
        case LocalAuthExceptionCode.userCanceled:
        case LocalAuthExceptionCode.userRequestedFallback:
        case LocalAuthExceptionCode.systemCanceled:
          return PresenceCheck.canceled;
        default:
          return PresenceCheck.unavailable;
      }
    } on PlatformException {
      return PresenceCheck.unavailable;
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
            'Face ID est temporairement verrouillé. Utilisez le code de votre appareil ou votre mot de passe.',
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

  static Future<void> startBackupSetup() async {
    await _storage.write(key: _icloudAutoBackupKey, value: 'pending');
  }

  static Future<bool> backupSetupPending() async =>
      await _storage.read(key: _icloudAutoBackupKey) == 'pending';

  // A stale onboarding marker must never turn a linked or restored vault
  // into a new account. Preserve any explicit backup preference.
  static Future<void> finishPendingBackupSetup() async {
    if (await backupSetupPending()) await saveIcloudAutoBackup(false);
  }

  /// Returns null until a destination has been explicitly selected.
  static Future<bool?> readIcloudAutoBackup({String accountId = 'primary'}) async {
    try {
      final raw = await _storage.read(key: _backupKey(accountId));
      if (raw == '1') return true;
      if (raw == '0') return false;
      return null;
    } catch (_) {
      return null;
    }
  }

  static String _backupKey(String accountId) =>
      accountId == 'primary' ? _icloudAutoBackupKey : '${_icloudAutoBackupKey}_$accountId';

  static Future<void> saveIcloudAutoBackup(bool enabled, {String accountId = 'primary'}) async {
    await _storage.write(key: _backupKey(accountId), value: enabled ? '1' : '0');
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

  static Future<List<PinnedFieldRef>> readPinnedFields() async {
    try {
      final raw = await _storage.read(key: _pinnedFieldsKey);
      if (raw == null || raw.isEmpty) return const [];
      final decoded = jsonDecode(raw);
      if (decoded is! List) return const [];
      return decoded
          .map(PinnedFieldRef.fromJson)
          .whereType<PinnedFieldRef>()
          .toList();
    } catch (_) {
      return const [];
    }
  }

  static Future<bool> togglePinnedField(PinnedFieldRef ref) async {
    final current = List<PinnedFieldRef>.from(await readPinnedFields());
    final idx = current.indexWhere(
      (p) => p.itemId == ref.itemId && p.fieldKey == ref.fieldKey,
    );
    final bool nowPinned;
    if (idx >= 0) {
      current.removeAt(idx);
      nowPinned = false;
    } else {
      current.insert(0, ref);
      if (current.length > 12) {
        current.removeRange(12, current.length);
      }
      nowPinned = true;
    }
    try {
      await _writeSafely(
        _pinnedFieldsKey,
        jsonEncode(current.map((e) => e.toJson()).toList()),
      );
    } catch (_) {}
    return nowPinned;
  }

  static Future<void> removePinnedField(String itemId, String fieldKey) async {
    final current = List<PinnedFieldRef>.from(await readPinnedFields());
    current.removeWhere((p) => p.itemId == itemId && p.fieldKey == fieldKey);
    try {
      await _writeSafely(
        _pinnedFieldsKey,
        jsonEncode(current.map((e) => e.toJson()).toList()),
      );
    } catch (_) {}
  }

  static Future<Map<String, VaultCustomMeta>> readVaultMetaMap() async {
    try {
      final raw = await _storage.read(key: _vaultMetaKey);
      if (raw == null || raw.isEmpty) return const {};
      final decoded = jsonDecode(raw);
      if (decoded is! Map) return const {};
      final out = <String, VaultCustomMeta>{};
      for (final entry in decoded.entries) {
        out[entry.key.toString()] = VaultCustomMeta.fromJson(entry.value);
      }
      return out;
    } catch (_) {
      return const {};
    }
  }

  static Future<void> saveVaultMeta(String vaultId, VaultCustomMeta meta) async {
    final map = Map<String, VaultCustomMeta>.from(await readVaultMetaMap());
    map[vaultId] = meta;
    try {
      await _writeSafely(
        _vaultMetaKey,
        jsonEncode(map.map((k, v) => MapEntry(k, v.toJson()))),
      );
    } catch (_) {}
  }

  static Future<ItemSortMode> readItemSortMode() async {
    try {
      final raw = await _storage.read(key: _itemSortKey);
      for (final mode in ItemSortMode.values) {
        if (mode.name == raw) return mode;
      }
    } catch (_) {}
    return ItemSortMode.titleAsc;
  }

  static Future<void> saveItemSortMode(ItemSortMode mode) async {
    try {
      await _writeSafely(_itemSortKey, mode.name);
    } catch (_) {}
  }

  static Future<Map<String, ItemUsageStats>> readItemUsageMap() async {
    try {
      final raw = await _storage.read(key: _itemUsageKey);
      if (raw == null || raw.isEmpty) return const {};
      final decoded = jsonDecode(raw);
      if (decoded is! Map) return const {};
      final out = <String, ItemUsageStats>{};
      for (final entry in decoded.entries) {
        if (entry.value is Map) {
          final map = entry.value as Map;
          out[entry.key.toString()] = ItemUsageStats(
            count: (map['c'] as num?)?.toInt() ?? 0,
            lastUsedMs: (map['t'] as num?)?.toInt() ?? 0,
          );
        }
      }
      return out;
    } catch (_) {
      return const {};
    }
  }

  static Future<void> recordItemUse(String itemId) async {
    try {
      final current = Map<String, ItemUsageStats>.from(await readItemUsageMap());
      final prev = current[itemId];
      current[itemId] = ItemUsageStats(
        count: (prev?.count ?? 0) + 1,
        lastUsedMs: DateTime.now().millisecondsSinceEpoch,
      );
      final encoded = current.map(
        (k, v) => MapEntry(k, {'c': v.count, 't': v.lastUsedMs}),
      );
      await _writeSafely(_itemUsageKey, jsonEncode(encoded));
    } catch (_) {}
  }

  static Future<LastAccountDisplay?> readLastAccountDisplay() async {
    try {
      final raw = await _storage.read(key: _lastAccountKey);
      if (raw == null || raw.isEmpty) return null;
      final decoded = jsonDecode(raw);
      if (decoded is! Map) return null;
      final name = decoded['name']?.toString().trim() ?? '';
      if (name.isEmpty) return null;
      return LastAccountDisplay(
        name: name,
        email: decoded['email']?.toString().trim() ?? '',
        color: decoded['color']?.toString().trim() ?? 'blue',
      );
    } catch (_) {
      return null;
    }
  }

  static Future<void> saveLastAccountDisplay({
    required String name,
    required String email,
    required String color,
  }) async {
    if (name.trim().isEmpty) return;
    try {
      await _writeSafely(
        _lastAccountKey,
        jsonEncode({
          'name': name.trim(),
          'email': email.trim(),
          'color': color.trim(),
        }),
      );
    } catch (_) {}
  }
}

class ICloudBackupBridge {
  // Keep the original primary directory readable. Each extra account rotates
  // only its own files, even when two accounts share the same Apple ID.
  static String accountPath(String root, String accountId) {
    if (accountId == 'primary') return root;
    if (!RegExp(r'^acc-[a-fA-F0-9-]+$').hasMatch(accountId)) {
      throw StateError('INVALID_BACKUP_PATH');
    }
    return '$root/accounts/$accountId';
  }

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

  static Future<int> syncFromVault({bool Function()? isCurrent}) async {
    if (!Platform.isIOS) return 0;
    try {
      if (!await accountTotpReady() || isCurrent?.call() == false) return 0;
      // First import any passkeys newly registered via the iOS Credential Provider Extension
      final pendingCxf = await _channel.invokeMethod<String>('peekPendingPasskeysCxf');
      if (pendingCxf != null && pendingCxf.isNotEmpty) {
        // Native sync only retires keys that are present in the vault readback.
        if (isCurrent?.call() == false) return 0;
        await importCxfJson(jsonPayload: pendingCxf);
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
      if (isCurrent?.call() == false) return 0;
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
      if (isCurrent?.call() == false) return 0;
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
      if (isCurrent?.call() == false) return 0;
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

  static Future<bool> hasIncomingTransfer() async {
    if (!Platform.isIOS) return false;
    return await _channel.invokeMethod<bool>('hasIncomingTransfer') == true;
  }

  static void setHandlers({required Future<void> Function() onReady}) {
    if (!Platform.isIOS) return;
    _channel.setMethodCallHandler((call) async {
      if (call.method == 'onCredentialExchangeReady' ||
          call.method == 'onCredentialExchangeError') {
        // Both notifications refer to state retained by iOS until consumed.
        await onReady();
      }
    });
  }

  static void clearHandlers() {
    if (!Platform.isIOS) return;
    _channel.setMethodCallHandler(null);
  }

  static Future<String?> peekPendingPayload() async {
    if (!Platform.isIOS) return null;
    return _channel.invokeMethod<String>('peekPendingPayload');
  }

  static Future<void> ackPendingPayload() async {
    if (!Platform.isIOS) return;
    await _channel.invokeMethod<void>('ackPendingPayload');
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

enum PresenceCheck { confirmed, canceled, unavailable }

import 'dart:io';

import 'package:file_picker/file_picker.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/add_account_sheet.dart';
import 'package:mobile/screens/demo_vault_screen.dart';
import 'package:mobile/screens/onboarding_steps.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/new_device_code.dart';
import 'package:mobile/theme.dart';

enum _GateFlow { welcome, link, create, unlock, recovery, postBiometric, postLockPolicy, postAutofill }

class GateScreen extends StatefulWidget {
  final String vaultPath;
  final VoidCallback onUnlocked;

  const GateScreen({
    super.key,
    required this.vaultPath,
    required this.onUnlocked,
  });

  @override
  State<GateScreen> createState() => _GateScreenState();
}

class _GateScreenState extends State<GateScreen> with WidgetsBindingObserver {
  String _text(String english, String french) =>
      WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr' ? french : english;
  final _emailCtrl = TextEditingController();
  String _comparison = '';
  final _pageCtrl = PageController();
  final _passwordCtrl = TextEditingController();
  final _confirmCtrl = TextEditingController();
  final _recoveryCtrl = TextEditingController();

  bool _loading = true;
  bool _busy = false;
  bool _hasRecovery = false;
  bool _biometricAvailable = false;
  bool _biometricSaved = false;
  bool _biometricDisabledByUser = false;
  String _biometricLabel = 'Face ID';
  bool _obscure = true;
  int _slideIndex = 0;
  String? _error;
  String? _busyMessage;

  _GateFlow _flow = _GateFlow.welcome;
  String? _pairingPayload;
  MobilePairingPreview? _pairingPreview;
  LastAccountDisplay? _lastAccount;
  String _freshMasterPassword = '';
  LockPolicy _lockPolicy = LockPolicy.balanced;
  bool _autoPromptedBio = false;
  bool _autoPromptScheduled = false;
  bool _authInFlight = false;
  bool _demoOpen = false;
  int _autoPromptRetries = 0;
  AppLifecycleState _appLifecycleState = AppLifecycleState.resumed;

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _appLifecycleState = WidgetsBinding.instance.lifecycleState ?? AppLifecycleState.resumed;
    _bootstrap();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _pageCtrl.dispose();
    _passwordCtrl.dispose();
    _emailCtrl.dispose();
    _confirmCtrl.dispose();
    _recoveryCtrl.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    _appLifecycleState = state;
    if (state == AppLifecycleState.paused || state == AppLifecycleState.hidden) {
      // Allow Face ID to trigger automatically again the next time the user returns to the app.
      _autoPromptedBio = false;
      _autoPromptScheduled = false;
      _autoPromptRetries = 0;
    } else if (state == AppLifecycleState.resumed) {
      _maybeAutoPromptBiometric();
    }
  }

  void _maybeAutoPromptBiometric() {
    if (_loading || _demoOpen || _busy || _authInFlight || _flow != _GateFlow.unlock) return;
    if (!_biometricSaved || _autoPromptedBio || _autoPromptScheduled) return;
    if (_appLifecycleState != AppLifecycleState.resumed) return;
    _autoPromptScheduled = true;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      Future<void>.delayed(const Duration(milliseconds: 120), () {
        _autoPromptScheduled = false;
        if (!mounted ||
            _busy ||
            _authInFlight ||
            _demoOpen ||
            _autoPromptedBio ||
            _flow != _GateFlow.unlock ||
            _appLifecycleState != AppLifecycleState.resumed) {
          return;
        }
        _autoPromptedBio = true;
        _unlockBiometric(fromAutoPrompt: true);
      });
    });
  }

  Future<void> _openDemo() async {
    if (_busy || _authInFlight || _demoOpen) return;
    _demoOpen = true;
    _passwordCtrl.clear();
    FocusScope.of(context).unfocus();
    try {
      await Navigator.of(context).push<void>(
        MaterialPageRoute(builder: (_) => const DemoVaultScreen()),
      );
    } finally {
      _demoOpen = false;
    }
  }

  Widget _demoButton() => TextButton(
    onPressed: _busy ? null : _openDemo,
    child: Text(_text('Try LocalVault', 'Essayer LocalVault')),
  );

  Future<void> _bootstrap() async {
    final exists = await vaultExists(path: widget.vaultPath);
    if (!exists) {
      await AutofillBridge.clearIndex();
    }
    final hasRec = exists ? await hasRecoveryCodeOnDisk(path: widget.vaultPath) : false;
    final bioAvail = await BiometricStore.canUseBiometrics();
    final bioLabel = bioAvail ? await BiometricStore.biometricLabel() : 'Face ID';
    final bioPref = await BiometricStore.readBiometricPreference();
    final bioSaved = exists && bioAvail && bioPref != false
        ? await BiometricStore.hasSavedSecret()
        : false;
    final policy = await BiometricStore.readLockPolicy();
    final lastAccount = exists ? await BiometricStore.readLastAccountDisplay() : null;
    if (!mounted) return;
    setState(() {
      _hasRecovery = hasRec;
      _biometricAvailable = bioAvail;
      _biometricLabel = bioLabel;
      _biometricSaved = bioSaved;
      _biometricDisabledByUser = bioPref == false;
      _lockPolicy = policy;
      _lastAccount = lastAccount;
      _flow = exists ? _GateFlow.unlock : _GateFlow.welcome;
      _loading = false;
    });
    _maybeAutoPromptBiometric();
  }

  Future<void> _handleSignInTap() async {
    final choice = await showSignInMethodSheet(context);
    if (!mounted || choice == null) return;
    if (choice == SignInChoice.scanQr) {
      await _openQrScanner();
    } else {
      await _openPasteCodeDialog();
    }
  }

  Future<void> _openQrScanner() async {
    setState(() => _error = null);
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        fullscreenDialog: true,
        builder: (_) => const QrScannerScreen(),
      ),
    );
    if (!mounted || scanned == null || scanned.trim().isEmpty) return;
    await _inspectPairingPayload(scanned.trim());
  }

  Future<void> _openPasteCodeDialog() async {
    setState(() => _error = null);
    final textCtrl = TextEditingController();
    final clip = await Clipboard.getData(Clipboard.kTextPlain);
    if (clip?.text != null && clip!.text!.trim().startsWith('{')) {
      textCtrl.text = clip.text!.trim();
    }
    if (!mounted) {
      textCtrl.dispose();
      return;
    }
    final raw = await showDialog<String>(
      context: context,
      builder: (ctx) => AlertDialog(
        title: const Text('Code de connexion'),
        content: TextField(
          controller: textCtrl,
          maxLines: 5,
          autocorrect: false,
          decoration: const InputDecoration(
            labelText: 'Collez le code depuis LocalVault sur votre Mac',
            hintText: '{"endpoint_id": ...}',
          ),
        ),
        actions: [
          TextButton(
            onPressed: () => Navigator.of(ctx).pop(),
            child: const Text('Annuler'),
          ),
          FilledButton(
            onPressed: () => Navigator.of(ctx).pop(textCtrl.text.trim()),
            child: const Text('Continuer'),
          ),
        ],
      ),
    );
    textCtrl.dispose();
    if (!mounted || raw == null || raw.isEmpty) return;
    await _inspectPairingPayload(raw);
  }

  Future<void> _inspectPairingPayload(String raw) async {
    setState(() {
      _busy = true;
      _busyMessage = 'Vérification du QR code…';
      _error = null;
    });
    try {
      final device = await previewDeviceLink(payload: raw);
      if (!mounted) return;
      if (device.request) {
        setState(() => _error = _text('Open the existing account on one device first.',
            'Ouvrez d’abord le compte existant sur l’un des appareils.'));
        ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(_error!)));
        return;
      }
      final preview = await previewPairingQr(payload: raw);
      if (!mounted) return;
      setState(() {
        _pairingPayload = raw;
        _pairingPreview = preview;
        _comparison = device.code;
        _flow = _GateFlow.link;
        _passwordCtrl.clear();
        _confirmCtrl.clear();
      });
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
      ScaffoldMessenger.of(context).showSnackBar(SnackBar(content: Text(_cleanError(err))));
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _busyMessage = null;
        });
      }
    }
  }

  Future<void> _beginPostOnboarding(String password) async {
    _freshMasterPassword = password;
    final done = await BiometricStore.isPostSetupDone();
    if (!mounted) return;
    if (done) {
      final bioPref = await BiometricStore.readBiometricPreference();
      if (_biometricAvailable && bioPref != false) {
        await BiometricStore.saveSecret(password);
      }
      if (mounted) widget.onUnlocked();
      return;
    }
    if (_biometricAvailable) {
      setState(() => _flow = _GateFlow.postBiometric);
    } else {
      setState(() => _flow = _GateFlow.postLockPolicy);
    }
  }

  Future<void> _openRestoreSheet() async {
    var sourceMode = 'file'; // 'file' | 'guardian'
    var authMode = 'password'; // 'password' | 'recovery'
    Uint8List? pickedBytes;
    String? pickedName;
    final guardianQrCtrl = TextEditingController();
    final passCtrl = TextEditingController();
    final recCodeCtrl = TextEditingController();
    final newPwCtrl = TextEditingController();
    String? localError;
    var working = false;

    final restoredPassword = await showModalBottomSheet<String>(
      context: context,
      isScrollControlled: true,
      showDragHandle: true,
      builder: (ctx) => StatefulBuilder(
        builder: (ctx, setSheetState) {
          final bottomInset = MediaQuery.of(ctx).viewInsets.bottom;
          return Padding(
            padding: EdgeInsets.fromLTRB(20, 4, 20, 20 + bottomInset),
            child: SingleChildScrollView(
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  const Text(
                    'Restaurer une sauvegarde',
                    style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                  ),
                  const SizedBox(height: 12),
                  SegmentedButton<String>(
                    segments: const [
                      ButtonSegment(value: 'file', label: Text('Fichier .lvbk')),
                      ButtonSegment(value: 'guardian', label: Text('Proche gardien')),
                    ],
                    selected: {sourceMode},
                    onSelectionChanged: working
                        ? null
                        : (sel) => setSheetState(() {
                              sourceMode = sel.first;
                              localError = null;
                            }),
                  ),
                  const SizedBox(height: 12),
                  if (sourceMode == 'file') ...[
                    OutlinedButton.icon(
                      onPressed: working
                          ? null
                          : () async {
                              final picked = await FilePicker.pickFiles(
                                type: FileType.any,
                              );
                              final file = picked.firstOrNull;
                              final filePath = file?.path;
                              if (file == null || filePath == null) return;
                              final bytes = await File(filePath).readAsBytes();
                              try {
                                final info = await inspectBackupBytes(bytes: bytes);
                                setSheetState(() {
                                  pickedBytes = bytes;
                                  pickedName =
                                      '${file.name} (LVBK v${info.version}${info.hasRecoverySlot ? ' · code secours inclus' : ''})';
                                  localError = null;
                                });
                              } catch (err) {
                                setSheetState(() => localError = _cleanError(err));
                              }
                            },
                      icon: const Icon(Icons.folder_open_rounded, size: 18),
                      label: Text(pickedName ?? _text('Choose a .lvbk file', 'Choisir un fichier .lvbk')),
                    ),
                  ] else ...[
                    Row(
                      children: [
                        Expanded(
                          child: OutlinedButton.icon(
                            onPressed: working
                                ? null
                                : () async {
                                    final scanned = await Navigator.of(ctx).push<String>(
                                      MaterialPageRoute(
                                        fullscreenDialog: true,
                                        builder: (_) => const QrScannerScreen(
                                          title: 'Scanner le QR du proche gardien',
                                        ),
                                      ),
                                    );
                                    if (scanned != null && scanned.trim().isNotEmpty) {
                                      setSheetState(() {
                                        guardianQrCtrl.text = scanned.trim();
                                        localError = null;
                                      });
                                    }
                                  },
                            icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                            label: const Text('Scanner le QR du gardien'),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 8),
                    TextField(
                      controller: guardianQrCtrl,
                      maxLines: 2,
                      decoration: const InputDecoration(
                        labelText: 'Ou coller le code du proche gardien',
                      ),
                    ),
                  ],
                  const SizedBox(height: 12),
                  SegmentedButton<String>(
                    segments: const [
                      ButtonSegment(value: 'password', label: Text('Mot de passe')),
                      ButtonSegment(value: 'recovery', label: Text('Code récupération')),
                    ],
                    selected: {authMode},
                    onSelectionChanged: working
                        ? null
                        : (sel) => setSheetState(() {
                              authMode = sel.first;
                              localError = null;
                            }),
                  ),
                  const SizedBox(height: 10),
                  if (authMode == 'password')
                    TextField(
                      controller: passCtrl,
                      obscureText: true,
                      decoration: const InputDecoration(labelText: 'Mot de passe'),
                    )
                  else ...[
                    TextField(
                      controller: recCodeCtrl,
                      decoration: const InputDecoration(
                        labelText: 'Code de récupération (Kit d\'urgence)',
                        hintText: 'LV-XXXX-XXXX-…',
                      ),
                    ),
                    const SizedBox(height: 8),
                    TextField(
                      controller: newPwCtrl,
                      obscureText: true,
                      decoration: const InputDecoration(
                        labelText: 'Nouveau mot de passe (8 caractères min.)',
                      ),
                    ),
                  ],
                  if (localError != null) ...[
                    const SizedBox(height: 10),
                    Text(localError!, style: TextStyle(color: Theme.of(ctx).colorScheme.error, fontSize: 13)),
                  ],
                  const SizedBox(height: 14),
                  FilledButton(
                    onPressed: working
                        ? null
                        : () async {
                            if (sourceMode == 'file' && pickedBytes == null) {
                              setSheetState(() => localError = 'Sélectionnez d\'abord un fichier .lvbk.');
                              return;
                            }
                            if (sourceMode == 'guardian' && guardianQrCtrl.text.trim().isEmpty) {
                              setSheetState(() => localError = 'Scannez ou collez le code de votre proche gardien.');
                              return;
                            }
                            setSheetState(() {
                              working = true;
                              localError = null;
                            });
                            try {
                              final device = Platform.isIOS ? 'iPhone LocalVault' : 'Mobile LocalVault';
                              final pass = authMode == 'password' ? passCtrl.text : '';
                              final rec = authMode == 'recovery' ? recCodeCtrl.text.trim() : '';
                              final newPw = authMode == 'recovery' ? newPwCtrl.text : '';
                              try {
                                await identifyThisDevice();
                                if (sourceMode == 'file') {
                                  await restoreVaultFromBackupBytes(
                                    path: widget.vaultPath,
                                    bytes: pickedBytes!,
                                    passphrase: pass,
                                    recoveryCode: rec,
                                    newMasterPassword: newPw,
                                    deviceName: device,
                                  );
                                } else {
                                  await restoreVaultFromGuardianQr(
                                    path: widget.vaultPath,
                                    restoreQr: guardianQrCtrl.text.trim(),
                                    passphrase: pass,
                                    recoveryCode: rec,
                                    newMasterPassword: newPw,
                                    deviceName: device,
                                  );
                                }
                              } catch (err) {
                                // The restored vault keeps its 2FA code: asked once on this phone.
                                if (!err.toString().contains(newDeviceNeedsTotp) || !ctx.mounted) rethrow;
                                await withNewDeviceCode(
                                  ctx,
                                  (totpCode) => unlockOrCreate(
                                    path: widget.vaultPath,
                                    password: authMode == 'password' ? pass : newPw,
                                    deviceName: device,
                                    create: false,
                                    totpCode: totpCode,
                                  ),
                                );
                              }
                              await BiometricStore.finishPendingBackupSetup();
                              if (ctx.mounted) {
                                Navigator.pop(ctx, authMode == 'password' ? pass : newPw);
                              }
                            } catch (err) {
                              setSheetState(() {
                                working = false;
                                localError = _cleanError(err);
                              });
                            }
                          },
                    child: Text(working ? 'Restauration en cours…' : 'Restaurer et ouvrir'),
                  ),
                ],
              ),
            ),
          );
        },
      ),
    );

    guardianQrCtrl.dispose();
    passCtrl.dispose();
    recCodeCtrl.dispose();
    newPwCtrl.dispose();

    if (restoredPassword != null && mounted) {
      await _beginPostOnboarding(restoredPassword);
    }
  }

  Future<void> _finishPostSetup() async {
    await BiometricStore.markPostSetupDone();
    _freshMasterPassword = '';
    if (mounted) widget.onUnlocked();
  }

  Future<void> _submitLinkDevice() async {
    final payload = _pairingPayload;
    if (payload == null) return;
    final password = _passwordCtrl.text;
    if (password.length < 8) {
      setState(() => _error = 'Utilisez au moins 8 caractères pour votre mot de passe.');
      return;
    }
    setState(() {
      _busy = true;
      _busyMessage = 'Connexion à ${_pairingPreview?.deviceName ?? 'votre appareil'}…';
      _error = null;
    });
    try {
      await identifyThisDevice();
      await BiometricStore.finishPendingBackupSetup();
      await linkDeviceFromQr(
        path: widget.vaultPath,
        password: password,
        deviceName: BiometricStore.deviceDisplayName(),
        qrPayload: payload,
      );
      _passwordCtrl.clear();
      await _beginPostOnboarding(password);
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) {
        setState(() {
          _busy = false;
          _busyMessage = null;
        });
      }
    }
  }

  Future<void> _submitCreate() async {
    final email = _emailCtrl.text.trim();
    if (!RegExp(r'^[^@\s]+@[^@\s]+\.[^@\s]+$').hasMatch(email)) {
      setState(() => _error = _text('Enter a valid email address.', 'Saisissez une adresse e-mail valide.'));
      return;
    }
    final password = _passwordCtrl.text;
    if (password.length < 10) {
      setState(() => _error = _text('Use at least 10 characters for your password.', 'Utilisez au moins 10 caractères pour votre mot de passe.'));
      return;
    }
    if (password != _confirmCtrl.text) {
      setState(() => _error = _text('The passwords do not match.', 'Les deux mots de passe ne correspondent pas.'));
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await identifyThisDevice();
      await unlockOrCreate(
        path: widget.vaultPath,
        password: password,
        deviceName: BiometricStore.deviceDisplayName(),
        create: true,
      );
      await BiometricStore.startBackupSetup();
      final account = (await listAccounts()).singleWhere((item) => item.active);
      await renameAccount(accountId: account.id, name: email.split('@').first, email: email, color: account.color);
      _emailCtrl.clear();
      _passwordCtrl.clear();
      _confirmCtrl.clear();
      await _beginPostOnboarding(password);
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _submitUnlock() async {
    final password = _passwordCtrl.text;
    if (password.isEmpty) {
      setState(() => _error = 'Entrez votre mot de passe.');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await withNewDeviceCode(
        context,
        (totpCode) => unlockOrCreate(
          path: widget.vaultPath,
          password: password,
          deviceName: BiometricStore.deviceDisplayName(),
          create: false,
          totpCode: totpCode,
        ),
      );
      final bioPref = await BiometricStore.readBiometricPreference();
      if (_biometricAvailable && bioPref != false) {
        try {
          await BiometricStore.saveSecret(password);
        } catch (_) {
          // Do not block vault unlock if Keychain storage is momentarily unavailable.
        }
      }
      _passwordCtrl.clear();
      if (mounted) widget.onUnlocked();
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _unlockBiometric({bool fromAutoPrompt = false}) async {
    if (_authInFlight || _busy) return;
    _authInFlight = true;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final result = await BiometricStore.authenticateAndReadSecret();
      if (!mounted) return;
      switch (result.outcome) {
        case BiometricAuthOutcome.success:
          final secret = result.secret!;
          await withNewDeviceCode(
            context,
            (totpCode) => unlockOrCreate(
              path: widget.vaultPath,
              password: secret,
              deviceName: BiometricStore.deviceDisplayName(),
              create: false,
              totpCode: totpCode,
            ),
          );
          if (mounted) widget.onUnlocked();
          return;
        case BiometricAuthOutcome.canceled:
          return;
        case BiometricAuthOutcome.transient:
          if (fromAutoPrompt && _autoPromptRetries < 1) {
            _autoPromptRetries++;
            _autoPromptedBio = false;
            Future<void>.delayed(const Duration(milliseconds: 350), () {
              if (mounted) _maybeAutoPromptBiometric();
            });
          } else if (!fromAutoPrompt && result.message != null) {
            setState(() => _error = result.message);
          }
          return;
        case BiometricAuthOutcome.noSavedSecret:
          setState(() {
            _biometricSaved = false;
            _error =
                'Saisissez votre mot de passe une fois pour réactiver $_biometricLabel.';
          });
          return;
        case BiometricAuthOutcome.unavailable:
        case BiometricAuthOutcome.failed:
          setState(
            () => _error = result.message ?? 'Impossible de lancer $_biometricLabel.',
          );
          return;
      }
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      _authInFlight = false;
      if (mounted) setState(() => _busy = false);
    }
  }

  Future<void> _submitRecovery() async {
    final code = _recoveryCtrl.text.trim();
    final newPw = _passwordCtrl.text;
    if (code.isEmpty || newPw.length < 10) {
      setState(() => _error = 'Saisissez le code LV-… et un nouveau mot de passe (10 car. min).');
      return;
    }
    if (newPw != _confirmCtrl.text) {
      setState(() => _error = 'Les deux nouveaux mots de passe ne correspondent pas.');
      return;
    }
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      await identifyThisDevice();
      await recoverWithCode(
        path: widget.vaultPath,
        recoveryCode: code,
        newPassword: newPw,
        deviceName: BiometricStore.deviceDisplayName(),
      );
      final bioPref = await BiometricStore.readBiometricPreference();
      if (_biometricSaved || (_biometricAvailable && bioPref != false)) {
        await BiometricStore.saveSecret(newPw);
      }
      _recoveryCtrl.clear();
      _passwordCtrl.clear();
      _confirmCtrl.clear();
      if (mounted) widget.onUnlocked();
    } catch (err) {
      if (!mounted) return;
      setState(() => _error = _cleanError(err));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  String _cleanError(Object err) => deviceUnlockError(err);

  @override
  Widget build(BuildContext context) {
    if (_loading) {
      return const Scaffold(body: Center(child: CircularProgressIndicator()));
    }

    switch (_flow) {
      case _GateFlow.postBiometric:
        return BiometricSetupScreen(
          masterPassword: _freshMasterPassword,
          onContinue: () => setState(() => _flow = _GateFlow.postLockPolicy),
        );
      case _GateFlow.postLockPolicy:
        return LockPolicyScreen(
          initialPolicy: _lockPolicy,
          standalone: false,
          onSaved: (policy) async {
            _lockPolicy = policy;
            final supported = await AutofillBridge.isSupported();
            if (!mounted) return;
            if (supported) {
              setState(() => _flow = _GateFlow.postAutofill);
            } else {
              await _finishPostSetup();
            }
          },
        );
      case _GateFlow.postAutofill:
        return AutofillSetupScreen(onDone: _finishPostSetup);
      case _GateFlow.welcome:
        return _buildWelcomeCarousel(context);
      case _GateFlow.unlock:
        return _buildMinimalUnlock(context);
      case _GateFlow.link:
        return _buildLinkForm(context);
      case _GateFlow.create:
        return _buildCreateForm(context);
      case _GateFlow.recovery:
        return _buildRecoveryForm(context);
    }
  }

  Widget _buildWelcomeCarousel(BuildContext context) {
    final isDark = Theme.of(context).brightness == Brightness.dark;
    final bottomBg = isDark ? const Color(0xFF111216) : Colors.white;
    final slides = [
      (
        icon: Icons.shield_rounded,
        badgeColor: Color(0xFFFFFFFF),
        iconColor: LocalVaultTheme.heroBlue,
        overline: _text('Welcome to', 'Bienvenue sur'),
        title: 'LocalVault',
        subtitle: _text('Your passwords stay encrypted on your devices, with optional backups.', 'Vos mots de passe chiffrés sur vos appareils, avec sauvegarde facultative.'),
      ),
      (
        icon: Icons.credit_card_rounded,
        badgeColor: Color(0xFF38BDF8),
        iconColor: Color(0xFF002366),
        overline: '',
        title: _text('More than passwords', 'Plus que de simples mots de passe'),
        subtitle: _text('Cards, SSH keys, secure notes, identities, Wi-Fi and two-factor codes.', 'Cartes bancaires, clés SSH, notes sécurisées, identités, Wi-Fi et codes 2FA.'),
      ),
      (
        icon: Icons.wifi_tethering_rounded,
        badgeColor: Color(0xFF34D399),
        iconColor: Color(0xFF064E3B),
        overline: '',
        title: _text('Link your devices', 'Synchro directe par QR code'),
        subtitle: Platform.isAndroid
            ? _text(
                'On the same Wi-Fi network, scan the QR code on your other device and compare the codes.',
                'Sur le même réseau Wi-Fi, scannez le QR code de votre autre appareil et comparez les codes.',
              )
            : _text('On the same Wi-Fi, scan the QR code on your Mac with your iPhone and compare the codes.', 'Sur le même Wi-Fi, scannez le QR code de votre Mac avec votre iPhone et comparez les codes.'),
      ),
      (
        icon: Icons.verified_user_rounded,
        badgeColor: Color(0xFFFBBF24),
        iconColor: Color(0xFF451A03),
        overline: '',
        title: _text('Secure by design', 'Sécurisé par conception'),
        subtitle: Platform.isAndroid
            ? _text(
                'Local encryption and optional biometric unlock on supported devices.',
                'Chiffrement local et déverrouillage biométrique facultatif sur les appareils compatibles.',
              )
            : _text('Argon2id + XChaCha20-Poly1305, Face ID and built-in iOS AutoFill.', 'Argon2id + XChaCha20-Poly1305, Face ID et remplissage automatique natif iOS.'),
      ),
    ];

    return AnnotatedRegion<SystemUiOverlayStyle>(
      value: SystemUiOverlayStyle.light,
      child: Scaffold(
      backgroundColor: bottomBg,
      body: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Expanded(
            flex: 11,
            child: ClipPath(
              clipper: _BottomCurveClipper(),
              child: Container(
                decoration: const BoxDecoration(
                  gradient: LinearGradient(
                    begin: Alignment.topCenter,
                    end: Alignment.bottomCenter,
                    colors: [LocalVaultTheme.heroBlue, LocalVaultTheme.heroBlueDeep],
                  ),
                ),
                child: SafeArea(
                  bottom: false,
                  child: Column(
                    children: [
                      Expanded(
                        child: PageView.builder(
                          controller: _pageCtrl,
                          itemCount: slides.length,
                          onPageChanged: (i) => setState(() => _slideIndex = i),
                          itemBuilder: (_, idx) {
                            final s = slides[idx];
                            return Center(
                              child: SingleChildScrollView(
                                padding: const EdgeInsets.symmetric(horizontal: 32, vertical: 8),
                                child: Column(
                                  mainAxisSize: MainAxisSize.min,
                                  children: [
                                    Container(
                                      width: 92,
                                      height: 92,
                                      decoration: BoxDecoration(
                                        color: s.badgeColor,
                                        borderRadius: BorderRadius.circular(26),
                                        boxShadow: [
                                          BoxShadow(
                                            color: Colors.black.withValues(alpha: 0.25),
                                            blurRadius: 24,
                                            offset: const Offset(0, 10),
                                          ),
                                        ],
                                      ),
                                      child: Icon(s.icon, size: 48, color: s.iconColor),
                                    ),
                                    const SizedBox(height: 28),
                                    if (s.overline.isNotEmpty) ...[
                                      Text(
                                        s.overline,
                                        style: const TextStyle(
                                          color: Colors.white70,
                                          fontSize: 17,
                                          fontWeight: FontWeight.w600,
                                        ),
                                      ),
                                      const SizedBox(height: 6),
                                    ],
                                    Text(
                                      s.title,
                                      textAlign: TextAlign.center,
                                      style: const TextStyle(
                                        color: Colors.white,
                                        fontSize: 30,
                                        fontWeight: FontWeight.w800,
                                        height: 1.15,
                                      ),
                                    ),
                                    const SizedBox(height: 14),
                                    Text(
                                      s.subtitle,
                                      textAlign: TextAlign.center,
                                      style: const TextStyle(
                                        color: Colors.white70,
                                        fontSize: 15.5,
                                        height: 1.4,
                                      ),
                                    ),
                                  ],
                                ),
                              ),
                            );
                          },
                        ),
                      ),
                      Padding(
                        padding: const EdgeInsets.only(bottom: 36),
                        child: Row(
                          mainAxisAlignment: MainAxisAlignment.center,
                          children: List.generate(slides.length, (i) {
                            final active = i == _slideIndex;
                            return AnimatedContainer(
                              duration: const Duration(milliseconds: 220),
                              margin: const EdgeInsets.symmetric(horizontal: 4),
                              width: active ? 9 : 8,
                              height: active ? 9 : 8,
                              decoration: BoxDecoration(
                                shape: BoxShape.circle,
                                color: active ? Colors.white : Colors.transparent,
                                border: Border.all(color: Colors.white, width: 1.4),
                              ),
                            );
                          }),
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
          SafeArea(
            top: false,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(24, 18, 24, 16),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  FilledButton(
                    onPressed: _busy ? null : _handleSignInTap,
                    child: Text(
                      _text('I already have an account', 'J’ai déjà un compte'),
                      style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
                    ),
                  ),
                  const SizedBox(height: 8),
                  Text(
                    _text('Link another device or create your account directly on this phone.',
                        'Associez un autre appareil ou créez votre compte directement sur ce téléphone.'),
                    textAlign: TextAlign.center,
                    style: TextStyle(
                      fontSize: 12,
                      color: Theme.of(context).colorScheme.onSurfaceVariant,
                      height: 1.35,
                    ),
                  ),
                  const SizedBox(height: 10),
                  OutlinedButton(
                    onPressed: _busy
                        ? null
                        : () => setState(() {
                              _flow = _GateFlow.create;
                              _error = null;
                            }),
                    child: Text(
                      _text('Create an account', 'Créer un compte'),
                      style: const TextStyle(fontSize: 15, fontWeight: FontWeight.w600),
                    ),
                  ),
                  const SizedBox(height: 6),
                  Wrap(
                    alignment: WrapAlignment.center,
                    children: [
                      _demoButton(),
                      TextButton(
                        onPressed: _busy ? null : _openRestoreSheet,
                        child: Text(_text('Restore my vaults', 'Récupérer mes coffres')),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    ),
    );
  }

  /// Minimalist daily lock screen modeled on 1Password iOS (medallion + single field + inline Face ID icon).
  Widget _buildMinimalUnlock(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final isDark = Theme.of(context).brightness == Brightness.dark;
    return Scaffold(
      backgroundColor: isDark ? LocalVaultTheme.surfaceDark : Colors.white,
      body: SafeArea(
        child: Center(
          child: SingleChildScrollView(
            padding: const EdgeInsets.symmetric(horizontal: 28, vertical: 24),
            child: ConstrainedBox(
              constraints: const BoxConstraints(maxWidth: 380),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Center(
                    child: Container(
                      width: 88,
                      height: 88,
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        gradient: RadialGradient(
                          colors: [
                            scheme.primary.withValues(alpha: 0.2),
                            scheme.primary,
                          ],
                        ),
                        border: Border.all(
                          color: isDark ? Colors.white24 : Colors.black12,
                          width: 4,
                        ),
                        boxShadow: [
                          BoxShadow(
                            color: scheme.primary.withValues(alpha: 0.22),
                            blurRadius: 20,
                            offset: const Offset(0, 6),
                          ),
                        ],
                      ),
                      child: const Center(
                        child: CircleAvatar(
                          radius: 24,
                          backgroundColor: Colors.white,
                          child: Icon(Icons.key_rounded, color: Color(0xFF0B1220), size: 28),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(height: 22),
                  const Text(
                    'LocalVault',
                    textAlign: TextAlign.center,
                    style: TextStyle(fontSize: 22, fontWeight: FontWeight.w800),
                  ),
                  if (_lastAccount != null) ...[
                    const SizedBox(height: 10),
                    Center(
                      child: Container(
                        padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 6),
                        decoration: BoxDecoration(
                          color: isDark
                              ? Colors.white.withValues(alpha: 0.06)
                              : Colors.black.withValues(alpha: 0.045),
                          borderRadius: BorderRadius.circular(999),
                        ),
                        child: Row(
                          mainAxisSize: MainAxisSize.min,
                          children: [
                            CircleAvatar(
                              radius: 10,
                              backgroundColor: accountColorFromKey(_lastAccount!.color),
                              child: Text(
                                _lastAccount!.name.substring(0, 1).toUpperCase(),
                                style: const TextStyle(
                                  color: Colors.white,
                                  fontSize: 10,
                                  fontWeight: FontWeight.w700,
                                ),
                              ),
                            ),
                            const SizedBox(width: 8),
                            Flexible(
                              child: Text(
                                _lastAccount!.email.isNotEmpty
                                    ? '${_lastAccount!.name} · ${_lastAccount!.email}'
                                    : _lastAccount!.name,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: TextStyle(
                                  fontSize: 12.5,
                                  fontWeight: FontWeight.w600,
                                  color: scheme.onSurfaceVariant,
                                ),
                              ),
                            ),
                          ],
                        ),
                      ),
                    ),
                  ],
                  const SizedBox(height: 24),
                  TextField(
                    controller: _passwordCtrl,
                    obscureText: _obscure,
                    textInputAction: TextInputAction.done,
                    onSubmitted: (_) => _submitUnlock(),
                    onChanged: (_) => setState(() {}),
                    decoration: InputDecoration(
                      hintText: 'Entrez votre mot de passe',
                      suffixIcon: _busy
                          ? const Padding(
                              padding: EdgeInsets.all(12),
                              child: SizedBox(
                                width: 20,
                                height: 20,
                                child: CircularProgressIndicator(strokeWidth: 2),
                              ),
                            )
                          : _passwordCtrl.text.isNotEmpty
                              ? IconButton(
                                  icon: Icon(Icons.arrow_circle_right_rounded, color: scheme.primary, size: 28),
                                  onPressed: _submitUnlock,
                                )
                              : _biometricSaved
                                  ? IconButton(
                                      tooltip: 'Déverrouiller avec $_biometricLabel',
                                      icon: Icon(Icons.face_rounded, color: scheme.primary, size: 26),
                                      onPressed: _unlockBiometric,
                                    )
                                  : IconButton(
                                      icon: Icon(
                                        _obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined,
                                      ),
                                      onPressed: () => setState(() => _obscure = !_obscure),
                                    ),
                    ),
                  ),
                  if (_biometricAvailable && !_biometricDisabledByUser) ...[
                    const SizedBox(height: 14),
                    FilledButton.tonalIcon(
                      onPressed: _busy
                          ? null
                          : () {
                              if (_biometricSaved) {
                                _unlockBiometric();
                              } else {
                                final err = BiometricStore.lastStorageError;
                                setState(() {
                                  _error = err != null
                                      ? _text(
                                          'Secure storage unavailable ($err). Enter your password.',
                                          'Stockage sécurisé indisponible ($err). Saisissez votre mot de passe.',
                                        )
                                      : 'Saisissez votre mot de passe une fois pour enregistrer $_biometricLabel sur cet appareil.';
                                });
                              }
                            },
                      icon: const Icon(Icons.face_rounded, size: 22),
                      label: Text('Déverrouiller avec $_biometricLabel'),
                      style: FilledButton.styleFrom(
                        padding: const EdgeInsets.symmetric(vertical: 14),
                        shape: RoundedRectangleBorder(borderRadius: BorderRadius.circular(14)),
                      ),
                    ),
                  ],
                  const SizedBox(height: 14),
                  if (_error != null)
                    Text(
                      _error!,
                      textAlign: TextAlign.center,
                      style: TextStyle(color: scheme.error, fontSize: 13.5),
                    )
                  else
                    Text(
                      _biometricAvailable && !_biometricSaved && !_biometricDisabledByUser
                          ? 'Déverrouillez une fois avec votre mot de passe pour activer $_biometricLabel automatiquement.'
                          : 'LocalVault est verrouillé.',
                      textAlign: TextAlign.center,
                      style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 14),
                    ),
                  if (_hasRecovery) ...[
                    const SizedBox(height: 18),
                    TextButton(
                      onPressed: _busy
                          ? null
                          : () => setState(() {
                                _flow = _GateFlow.recovery;
                                _error = null;
                              }),
                      child: const Text('Mot de passe oublié ? Code de récupération'),
                    ),
                  ],
                  TextButton(
                    onPressed: _busy ? null : _openRestoreSheet,
                    child: const Text('Restaurer une sauvegarde (.lvbk ou proche gardien)'),
                  ),
                  _demoButton(),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Widget _buildLinkForm(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final deviceName = _pairingPreview?.deviceName ?? 'Votre appareil';
    return Scaffold(
      appBar: AppBar(
        leading: IconButton(
          icon: const Icon(Icons.arrow_back_ios_new_rounded),
          onPressed: _busy ? null : () => setState(() => _flow = _GateFlow.welcome),
        ),
        title: const Text('Connecter un appareil', style: TextStyle(fontWeight: FontWeight.w700)),
      ),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(22),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(14),
                  child: Row(
                    children: [
                      Container(
                        width: 44,
                        height: 44,
                        decoration: BoxDecoration(
                          color: scheme.primary.withValues(alpha: 0.12),
                          borderRadius: BorderRadius.circular(12),
                        ),
                        child: Icon(Icons.laptop_mac_rounded, color: scheme.primary),
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              'Appareil détecté',
                              style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant),
                            ),
                            Text(
                              deviceName,
                              style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w700),
                            ),
                            Text(_text('Compare with the Mac', 'À comparer avec le Mac')),
                            Text(_comparison, style: Theme.of(context).textTheme.titleLarge),
                          ],
                        ),
                      ),
                      TextButton(
                        onPressed: _busy ? null : _openQrScanner,
                        child: const Text('Rescanner'),
                      ),
                    ],
                  ),
                ),
              ),
              const SizedBox(height: 18),
              Text(
                'Choisissez le mot de passe qui protégera votre coffre sur cet appareil (vous pouvez utiliser le même que sur votre Mac).',
                style: TextStyle(fontSize: 14, color: scheme.onSurfaceVariant, height: 1.4),
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _passwordCtrl,
                obscureText: _obscure,
                textInputAction: TextInputAction.done,
                onSubmitted: (_) => _submitLinkDevice(),
                decoration: InputDecoration(
                  labelText: 'Mot de passe',
                  suffixIcon: IconButton(
                    icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                    onPressed: () => setState(() => _obscure = !_obscure),
                  ),
                ),
              ),
              if (_busyMessage != null) ...[
                const SizedBox(height: 12),
                Text(_busyMessage!, style: TextStyle(color: scheme.primary, fontSize: 13.5)),
              ],
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(_error!, style: TextStyle(color: scheme.error, fontSize: 13.5)),
              ],
              const SizedBox(height: 20),
              FilledButton.icon(
                onPressed: _busy ? null : _submitLinkDevice,
                icon: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                      )
                    : const Icon(Icons.sync_rounded),
                label: Text(
                  _busy ? 'Synchronisation…' : 'Connexion',
                  style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildCreateForm(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      appBar: AppBar(
        leading: IconButton(
          icon: const Icon(Icons.arrow_back_ios_new_rounded),
          onPressed: _busy ? null : () => setState(() => _flow = _GateFlow.welcome),
        ),
        title: Text(_text('Create a new vault', 'Créer un nouveau coffre'), style: const TextStyle(fontWeight: FontWeight.w700)),
      ),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(22),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Text(
                _text('Your email identifies this account locally. Choose a password of at least 10 characters.',
                    'Votre e-mail identifie ce compte localement. Choisissez un mot de passe de 10 caractères minimum.'),
                style: TextStyle(fontSize: 14, color: scheme.onSurfaceVariant, height: 1.4),
              ),
              const SizedBox(height: 18),
              TextField(
                controller: _emailCtrl,
                keyboardType: TextInputType.emailAddress,
                autocorrect: false,
                autofillHints: const [AutofillHints.email],
                decoration: InputDecoration(labelText: _text('Email', 'E-mail')),
              ),
              const SizedBox(height: 18),
              TextField(
                controller: _passwordCtrl,
                obscureText: _obscure,
                decoration: InputDecoration(
                  labelText: _text('Password', 'Mot de passe'),
                  suffixIcon: IconButton(
                    icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                    onPressed: () => setState(() => _obscure = !_obscure),
                  ),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _confirmCtrl,
                obscureText: _obscure,
                decoration: InputDecoration(labelText: _text('Confirm password', 'Confirmer le mot de passe')),
                onSubmitted: (_) => _submitCreate(),
              ),
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(_error!, style: TextStyle(color: scheme.error, fontSize: 13.5)),
              ],
              const SizedBox(height: 20),
              FilledButton(
                onPressed: _busy ? null : _submitCreate,
                child: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                      )
                    : Text(_text('Create my vault', 'Créer mon coffre'), style: const TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
              ),
              const SizedBox(height: 12),
              TextButton.icon(
                onPressed: _busy ? null : _handleSignInTap,
                icon: const Icon(Icons.qr_code_scanner_rounded, size: 18),
                label: Text(_text('Already using LocalVault? Scan a QR code', 'Déjà sur LocalVault ? Scanner un QR code')),
              ),
            ],
          ),
        ),
      ),
    );
  }

  Widget _buildRecoveryForm(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      appBar: AppBar(
        leading: IconButton(
          icon: const Icon(Icons.arrow_back_ios_new_rounded),
          onPressed: _busy ? null : () => setState(() => _flow = _GateFlow.unlock),
        ),
        title: const Text('Code de récupération', style: TextStyle(fontWeight: FontWeight.w700)),
      ),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.all(22),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              TextField(
                controller: _recoveryCtrl,
                autocorrect: false,
                decoration: const InputDecoration(
                  labelText: 'Code de récupération',
                  hintText: 'LV-XXXX-XXXX-…',
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _passwordCtrl,
                obscureText: _obscure,
                decoration: InputDecoration(
                  labelText: 'Nouveau mot de passe',
                  suffixIcon: IconButton(
                    icon: Icon(_obscure ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                    onPressed: () => setState(() => _obscure = !_obscure),
                  ),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _confirmCtrl,
                obscureText: _obscure,
                decoration: const InputDecoration(labelText: 'Confirmer le nouveau mot de passe'),
                onSubmitted: (_) => _submitRecovery(),
              ),
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(_error!, style: TextStyle(color: scheme.error, fontSize: 13.5)),
              ],
              const SizedBox(height: 20),
              FilledButton(
                onPressed: _busy ? null : _submitRecovery,
                child: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                      )
                    : const Text('Récupérer le coffre', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _BottomCurveClipper extends CustomClipper<Path> {
  @override
  Path getClip(Size size) {
    final path = Path()
      ..lineTo(0, size.height - 28)
      ..quadraticBezierTo(size.width / 2, size.height + 16, size.width, size.height - 28)
      ..lineTo(size.width, 0)
      ..close();
    return path;
  }

  @override
  bool shouldReclip(covariant CustomClipper<Path> oldClipper) => false;
}

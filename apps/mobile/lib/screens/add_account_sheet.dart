import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:mobile/widgets/new_device_code.dart';

const List<({String id, String label, Color color})> kAccountColors = [
  (id: 'blue', label: 'Bleu', color: Color(0xFF0071E3)),
  (id: 'indigo', label: 'Indigo', color: Color(0xFF6366F1)),
  (id: 'emerald', label: 'Émeraude', color: Color(0xFF10B981)),
  (id: 'amber', label: 'Ambre', color: Color(0xFFF59E0B)),
  (id: 'rose', label: 'Rose', color: Color(0xFFF43F5E)),
  (id: 'slate', label: 'Ardoise', color: Color(0xFF64748B)),
];

Color accountColorFromKey(String key) {
  for (final item in kAccountColors) {
    if (item.id == key) return item.color;
  }
  return kAccountColors.first.color;
}

class AddAccountSheet extends StatefulWidget {
  final String biometricLabel;

  const AddAccountSheet({
    super.key,
    this.biometricLabel = 'Face ID',
  });

  @override
  State<AddAccountSheet> createState() => _AddAccountSheetState();
}

class _AddAccountSheetState extends State<AddAccountSheet> {
  final _nameCtrl = TextEditingController();
  final _emailCtrl = TextEditingController();
  final _payloadCtrl = TextEditingController();
  final _passCtrl = TextEditingController();
  final _confirmCtrl = TextEditingController();

  String _color = 'emerald';
  bool _obscurePass = true;
  bool _obscureConfirm = true;
  bool _rememberFaceId = true;
  bool _busy = false;
  String? _error;
  MobilePairingPreview? _pairingPreview;

  @override
  void initState() {
    super.initState();
    _payloadCtrl.addListener(_onPayloadChanged);
    _passCtrl.addListener(_onFormChanged);
    _confirmCtrl.addListener(_onFormChanged);
    _nameCtrl.addListener(_onFormChanged);
  }

  @override
  void dispose() {
    _payloadCtrl.removeListener(_onPayloadChanged);
    _passCtrl.removeListener(_onFormChanged);
    _confirmCtrl.removeListener(_onFormChanged);
    _nameCtrl.removeListener(_onFormChanged);
    _nameCtrl.dispose();
    _emailCtrl.dispose();
    _payloadCtrl.dispose();
    _passCtrl.dispose();
    _confirmCtrl.dispose();
    super.dispose();
  }

  void _onFormChanged() {
    if (mounted) setState(() {});
  }

  Future<void> _onPayloadChanged() async {
    final raw = _payloadCtrl.text.trim();
    if (raw.isEmpty) {
      if (_pairingPreview != null && mounted) {
        setState(() => _pairingPreview = null);
      }
      return;
    }
    try {
      final preview = await previewPairingQr(payload: raw);
      if (!mounted) return;
      setState(() {
        _pairingPreview = preview;
        _error = null;
        final qrName = (preview.accountName ?? '').trim();
        final qrEmail = (preview.accountEmail ?? '').trim();
        final qrColor = (preview.accountColor ?? '').trim();
        if (_nameCtrl.text.trim().isEmpty) {
          if (qrName.isNotEmpty) {
            _nameCtrl.text = qrName;
          } else if (preview.deviceName.trim().isNotEmpty) {
            _nameCtrl.text = preview.deviceName.trim();
          }
        }
        if (_emailCtrl.text.trim().isEmpty && qrEmail.isNotEmpty) {
          _emailCtrl.text = qrEmail;
        }
        if (qrColor.isNotEmpty && kAccountColors.any((c) => c.id == qrColor)) {
          _color = qrColor;
        }
      });
    } catch (_) {
      if (mounted && _pairingPreview != null) {
        setState(() => _pairingPreview = null);
      }
    }
  }

  Future<void> _scanQr() async {
    final scanned = await Navigator.of(context).push<String>(
      MaterialPageRoute(
        builder: (_) => const QrScannerScreen(
          title: 'Se connecter à un compte',
          stepOne: 'Sur votre Mac ou PC, ouvrez LocalVault > menu Comptes > Partager ce compte (QR).',
          stepTwo: 'Scannez le QR code affiché ou collez le code d\'appairage.',
        ),
      ),
    );
    if (!mounted || scanned == null || scanned.trim().isEmpty) return;
    _payloadCtrl.text = scanned.trim();
    await _onPayloadChanged();
  }

  bool get _hasUpper => RegExp(r'[A-Z]').hasMatch(_passCtrl.text);
  bool get _hasDigit => RegExp(r'\d').hasMatch(_passCtrl.text);
  bool get _hasSymbol => RegExp(r'[^A-Za-z0-9]').hasMatch(_passCtrl.text);
  bool get _passwordsMatch =>
      _passCtrl.text.isNotEmpty && _passCtrl.text == _confirmCtrl.text;

  bool get _canSubmit {
    if (_busy) return false;
    return _payloadCtrl.text.trim().isNotEmpty &&
        _passCtrl.text.length >= 8 &&
        _passwordsMatch;
  }

  Future<void> _submit() async {
    if (!_canSubmit) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final deviceName = BiometricStore.deviceDisplayName();
      final password = _passCtrl.text;
      await identifyThisDevice();
      final account = await joinSecondaryAccount(
        name: _nameCtrl.text.trim(),
        email: _emailCtrl.text.trim(),
        color: _color,
        password: password,
        deviceName: deviceName,
        qrPayload: _payloadCtrl.text.trim(),
      );
      if (_rememberFaceId) {
        try {
          await BiometricStore.saveAccountSecret(account.id, password);
        } catch (_) {}
      }
      if (!mounted) return;
      Navigator.of(context).pop(account);
    } catch (err) {
      if (!mounted) return;
      setState(() {
        _busy = false;
        _error = err.toString().replaceFirst('AnyhowException(', '').replaceFirst(')', '');
      });
    }
  }

  Widget _critPill(String label, {required bool met}) {
    final Color fg = met ? const Color(0xFF16A34A) : const Color(0xFFDC2626);
    final Color bg = fg.withValues(alpha: met ? 0.12 : 0.10);
    final Color border = fg.withValues(alpha: met ? 0.40 : 0.42);
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
      decoration: BoxDecoration(
        color: bg,
        borderRadius: BorderRadius.circular(999),
        border: Border.all(color: border),
      ),
      child: Text(
        met ? '$label ✓' : label,
        style: TextStyle(fontSize: 11, fontWeight: FontWeight.w600, color: fg),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final bottomInset = MediaQuery.of(context).viewInsets.bottom;

    return PopScope(
      canPop: !_busy,
      child: _accountForm(scheme, bottomInset),
    );
  }

  Widget _accountForm(ColorScheme scheme, double bottomInset) {
    return Padding(
      padding: EdgeInsets.only(bottom: bottomInset),
      child: SafeArea(
        top: false,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(20, 4, 20, 20),
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Text(
                'Se connecter à un compte',
                style: TextStyle(fontSize: 19, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 6),
              Text(
                'Créez ou ouvrez votre compte sur LocalVault sur Mac / PC, puis scannez son QR code pour le connecter ici.',
                style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant, height: 1.35),
              ),
              const SizedBox(height: 14),
              FilledButton.tonalIcon(
                onPressed: _busy ? null : _scanQr,
                icon: const Icon(Icons.qr_code_scanner_rounded),
                label: const Text('Scanner le QR code depuis Mac / PC'),
              ),
              const SizedBox(height: 10),
              TextField(
                controller: _payloadCtrl,
                minLines: 2,
                maxLines: 3,
                autocorrect: false,
                enabled: !_busy,
                decoration: const InputDecoration(
                  labelText: 'Code d\'appairage',
                  hintText: 'Scannez le QR code ou collez le code reçu…',
                  border: OutlineInputBorder(),
                ),
              ),
              if (_pairingPreview != null) ...[
                const SizedBox(height: 8),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 8),
                  decoration: BoxDecoration(
                    color: const Color(0xFF16A34A).withValues(alpha: 0.10),
                    borderRadius: BorderRadius.circular(10),
                    border: Border.all(color: const Color(0xFF16A34A).withValues(alpha: 0.35)),
                  ),
                  child: Row(
                    children: [
                      const Icon(Icons.check_circle_rounded, color: Color(0xFF16A34A), size: 18),
                      const SizedBox(width: 8),
                      Expanded(
                        child: Text(
                          (_pairingPreview!.accountName?.isNotEmpty ?? false)
                              ? '${_pairingPreview!.accountName} · ${_pairingPreview!.deviceName}'
                              : 'Appareil détecté : ${_pairingPreview!.deviceName}',
                          style: const TextStyle(
                            fontSize: 13,
                            fontWeight: FontWeight.w600,
                            color: Color(0xFF16A34A),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
              ],
              const SizedBox(height: 12),
              TextField(
                controller: _nameCtrl,
                enabled: !_busy,
                textCapitalization: TextCapitalization.words,
                decoration: const InputDecoration(
                  labelText: 'Nom du compte (optionnel)',
                  hintText: 'Prénom Nom, Travail, Personnel…',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _emailCtrl,
                enabled: !_busy,
                keyboardType: TextInputType.emailAddress,
                autocorrect: false,
                decoration: const InputDecoration(
                  labelText: 'Adresse e-mail (optionnel)',
                  hintText: 'prenom@exemple.fr',
                  border: OutlineInputBorder(),
                ),
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  Text(
                    'Couleur',
                    style: TextStyle(fontSize: 13, fontWeight: FontWeight.w600, color: scheme.onSurfaceVariant),
                  ),
                  const SizedBox(width: 12),
                  for (final c in kAccountColors)
                    Padding(
                      padding: const EdgeInsets.only(right: 8),
                      child: GestureDetector(
                        onTap: _busy ? null : () => setState(() => _color = c.id),
                        child: Container(
                          width: 26,
                          height: 26,
                          decoration: BoxDecoration(
                            color: c.color,
                            shape: BoxShape.circle,
                            border: _color == c.id
                                ? Border.all(color: scheme.onSurface, width: 2.5)
                                : null,
                          ),
                          child: _color == c.id
                              ? const Icon(Icons.check_rounded, size: 15, color: Colors.white)
                              : null,
                        ),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 14),
              TextField(
                controller: _passCtrl,
                enabled: !_busy,
                obscureText: _obscurePass,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: 'Mot de passe local (8+ caractères)',
                  border: const OutlineInputBorder(),
                  suffixIcon: IconButton(
                    icon: Icon(_obscurePass ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                    onPressed: () => setState(() => _obscurePass = !_obscurePass),
                  ),
                ),
              ),
              const SizedBox(height: 8),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  _critPill('8+ car.', met: _passCtrl.text.length >= 8),
                  _critPill('Majuscule', met: _hasUpper),
                  _critPill('Chiffre', met: _hasDigit),
                  _critPill('Symbole', met: _hasSymbol),
                  _critPill('Identique', met: _passwordsMatch),
                ],
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _confirmCtrl,
                enabled: !_busy,
                obscureText: _obscureConfirm,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: 'Confirmer le mot de passe',
                  border: const OutlineInputBorder(),
                  suffixIcon: IconButton(
                    icon: Icon(_obscureConfirm ? Icons.visibility_outlined : Icons.visibility_off_outlined),
                    onPressed: () => setState(() => _obscureConfirm = !_obscureConfirm),
                  ),
                ),
              ),
              const SizedBox(height: 8),
              SwitchListTile(
                contentPadding: EdgeInsets.zero,
                title: Text(
                  'Mémoriser avec ${widget.biometricLabel}',
                  style: const TextStyle(fontSize: 14, fontWeight: FontWeight.w600),
                ),
                subtitle: const Text('Déverrouille automatiquement ce compte au changement de profil.', style: TextStyle(fontSize: 12)),
                value: _rememberFaceId,
                onChanged: _busy ? null : (v) => setState(() => _rememberFaceId = v),
              ),
              if (_error != null) ...[
                const SizedBox(height: 8),
                Container(
                  padding: const EdgeInsets.all(10),
                  decoration: BoxDecoration(
                    color: scheme.errorContainer,
                    borderRadius: BorderRadius.circular(10),
                  ),
                  child: Text(
                    _error!,
                    style: TextStyle(color: scheme.onErrorContainer, fontSize: 13),
                  ),
                ),
              ],
              const SizedBox(height: 14),
              FilledButton(
                onPressed: _canSubmit ? _submit : null,
                child: _busy
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                      )
                    : const Text('Se connecter et synchroniser'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

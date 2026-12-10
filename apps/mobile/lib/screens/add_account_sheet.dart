import 'package:material_ui/material_ui.dart';
import 'package:mobile/screens/qr_scanner_screen.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/src/rust/api/vault.dart';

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
  /// `'join'` to connect/pair an existing shared account, or `'create'` to create a new local account.
  final String initialTab;
  final String biometricLabel;

  const AddAccountSheet({
    super.key,
    this.initialTab = 'join',
    this.biometricLabel = 'Face ID',
  });

  @override
  State<AddAccountSheet> createState() => _AddAccountSheetState();
}

class _AddAccountSheetState extends State<AddAccountSheet> {
  late String _tab;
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
    _tab = widget.initialTab == 'create' ? 'create' : 'join';
    _color = _tab == 'create' ? 'indigo' : 'emerald';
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
        if (_nameCtrl.text.trim().isEmpty && preview.deviceName.trim().isNotEmpty) {
          _nameCtrl.text = preview.deviceName.trim();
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
          title: 'Connecter un autre compte',
          stepOne: 'Sur votre Mac ou PC, ouvrez LocalVault > menu Comptes > Partager ce compte (QR).',
          stepTwo: 'Scannez le QR code affiché ou collez le code d\'appairage.',
        ),
      ),
    );
    if (!mounted || scanned == null || scanned.trim().isEmpty) return;
    _payloadCtrl.text = scanned.trim();
    await _onPayloadChanged();
  }

  bool get _hasLen12 => _passCtrl.text.length >= 12;
  bool get _hasUpper => RegExp(r'[A-Z]').hasMatch(_passCtrl.text);
  bool get _hasDigit => RegExp(r'\d').hasMatch(_passCtrl.text);
  bool get _hasSymbol => RegExp(r'[^A-Za-z0-9]').hasMatch(_passCtrl.text);
  bool get _passwordsMatch =>
      _passCtrl.text.isNotEmpty && _passCtrl.text == _confirmCtrl.text;

  bool get _canSubmit {
    if (_busy) return false;
    if (_tab == 'join') {
      return _payloadCtrl.text.trim().isNotEmpty &&
          _passCtrl.text.length >= 8 &&
          _passwordsMatch;
    }
    final criteriaMet = [_hasLen12, _hasUpper, _hasDigit, _hasSymbol].where((e) => e).length;
    return _nameCtrl.text.trim().isNotEmpty &&
        _passCtrl.text.length >= 12 &&
        criteriaMet >= 3 &&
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
      final MobileAccount account;
      if (_tab == 'join') {
        account = await joinSecondaryAccount(
          name: _nameCtrl.text.trim(),
          email: _emailCtrl.text.trim(),
          color: _color,
          password: password,
          deviceName: deviceName,
          qrPayload: _payloadCtrl.text.trim(),
        );
      } else {
        account = await createSecondaryAccount(
          name: _nameCtrl.text.trim(),
          email: _emailCtrl.text.trim(),
          color: _color,
          password: password,
          deviceName: deviceName,
        );
      }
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

  Widget _critPill(String label, {required bool met, bool redWhenUnmet = false}) {
    final scheme = Theme.of(context).colorScheme;
    final Color fg;
    final Color bg;
    final Color border;
    if (met) {
      fg = const Color(0xFF16A34A);
      bg = const Color(0xFF16A34A).withValues(alpha: 0.12);
      border = const Color(0xFF16A34A).withValues(alpha: 0.4);
    } else if (redWhenUnmet) {
      fg = const Color(0xFFDC2626);
      bg = const Color(0xFFDC2626).withValues(alpha: 0.10);
      border = const Color(0xFFDC2626).withValues(alpha: 0.42);
    } else {
      fg = scheme.onSurfaceVariant;
      bg = scheme.surfaceContainerHighest.withValues(alpha: 0.55);
      border = scheme.outlineVariant;
    }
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
    final isJoin = _tab == 'join';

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
              Text(
                isJoin ? 'Se connecter à un compte' : 'Créer un compte local',
                style: const TextStyle(fontSize: 19, fontWeight: FontWeight.w700),
              ),
              const SizedBox(height: 12),
              SegmentedButton<String>(
                segments: const [
                  ButtonSegment(
                    value: 'join',
                    icon: Icon(Icons.qr_code_scanner_rounded, size: 18),
                    label: Text('Se connecter'),
                  ),
                  ButtonSegment(
                    value: 'create',
                    icon: Icon(Icons.person_add_alt_1_rounded, size: 18),
                    label: Text('Créer'),
                  ),
                ],
                selected: {_tab},
                onSelectionChanged: _busy
                    ? null
                    : (selection) {
                        setState(() {
                          _tab = selection.first;
                          _error = null;
                        });
                      },
              ),
              const SizedBox(height: 16),
              if (isJoin) ...[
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
                            'Appareil détecté : ${_pairingPreview!.deviceName}',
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
              ],
              TextField(
                controller: _nameCtrl,
                enabled: !_busy,
                textCapitalization: TextCapitalization.words,
                decoration: InputDecoration(
                  labelText: isJoin ? 'Nom du compte (optionnel)' : 'Nom du compte',
                  hintText: 'Travail, Personnel, Équipe…',
                  border: const OutlineInputBorder(),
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
                  labelText: isJoin
                      ? 'Mot de passe maître local (8+ caractères)'
                      : 'Mot de passe maître (12+ caractères)',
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
                  _critPill(isJoin ? '8+ car.' : '12+ car.', met: isJoin ? _passCtrl.text.length >= 8 : _hasLen12),
                  _critPill('Majuscule', met: _hasUpper),
                  _critPill('Chiffre', met: _hasDigit),
                  _critPill('Symbole', met: _hasSymbol),
                  _critPill('Identique', met: _passwordsMatch, redWhenUnmet: true),
                ],
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _confirmCtrl,
                enabled: !_busy,
                obscureText: _obscureConfirm,
                autocorrect: false,
                decoration: InputDecoration(
                  labelText: 'Confirmer le mot de passe maître',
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
                    : Text(isJoin ? 'Se connecter et synchroniser' : 'Créer et ouvrir le compte'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

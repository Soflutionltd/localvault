import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/biometric_store.dart';

enum SignInChoice { scanQr, pasteCode }

/// iOS-style bottom sheet matching the 1Password "S'identifier" modal.
Future<SignInChoice?> showSignInMethodSheet(BuildContext context) {
  final isFrench = WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr';
  final isDark = Theme.of(context).brightness == Brightness.dark;
  return showModalBottomSheet<SignInChoice>(
    context: context,
    isScrollControlled: true,
    backgroundColor: isDark ? const Color(0xFF181A20) : Colors.white,
    shape: const RoundedRectangleBorder(
      borderRadius: BorderRadius.vertical(top: Radius.circular(24)),
    ),
    builder: (ctx) {
      final scheme = Theme.of(ctx).colorScheme;
      return SafeArea(
        top: false,
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            // Header
            Padding(
              padding: const EdgeInsets.fromLTRB(16, 14, 16, 12),
              child: Stack(
                alignment: Alignment.center,
                children: [
                  Align(
                    alignment: Alignment.centerLeft,
                    child: TextButton(
                      onPressed: () => Navigator.of(ctx).pop(),
                      style: TextButton.styleFrom(
                        backgroundColor: isDark
                            ? Colors.white.withValues(alpha: 0.08)
                            : Colors.black.withValues(alpha: 0.05),
                        foregroundColor: scheme.onSurface,
                        padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
                        shape: const StadiumBorder(),
                      ),
                      child: Text(isFrench ? 'Annuler' : 'Cancel', style: const TextStyle(fontWeight: FontWeight.w600)),
                    ),
                  ),
                  Text(
                    isFrench ? 'S\'identifier' : 'Sign in',
                    style: const TextStyle(fontSize: 17, fontWeight: FontWeight.w700),
                  ),
                ],
              ),
            ),

            // Soft blue illustrated banner
            Container(
              height: 112,
              decoration: BoxDecoration(
                gradient: LinearGradient(
                  begin: Alignment.topLeft,
                  end: Alignment.bottomRight,
                  colors: isDark
                      ? [const Color(0xFF15294D), const Color(0xFF1E3A6E)]
                      : [const Color(0xFFDAE8FF), const Color(0xFFBBD4FF)],
                ),
              ),
              child: Row(
                mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                children: [
                  Icon(Icons.fingerprint_rounded, size: 32, color: scheme.primary.withValues(alpha: 0.45)),
                  Container(
                    width: 60,
                    height: 60,
                    decoration: BoxDecoration(
                      color: scheme.primary,
                      borderRadius: BorderRadius.circular(18),
                      boxShadow: [
                        BoxShadow(
                          color: scheme.primary.withValues(alpha: 0.3),
                          blurRadius: 14,
                          offset: const Offset(0, 6),
                        ),
                      ],
                    ),
                    child: const Icon(Icons.qr_code_2_rounded, color: Colors.white, size: 34),
                  ),
                  Icon(Icons.key_rounded, size: 30, color: scheme.primary.withValues(alpha: 0.45)),
                ],
              ),
            ),

            Padding(
              padding: const EdgeInsets.fromLTRB(20, 22, 20, 24),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  _SignInOptionTile(
                    icon: Icons.qr_code_scanner_rounded,
                    badgeColor: const Color(0xFFFFD885),
                    iconColor: const Color(0xFF8A5300),
                    title: isFrench ? 'Scanner le code QR' : 'Scan QR code',
                    subtitle: isFrench ? 'À partir de votre Mac ou autre appareil LocalVault' : 'From your Mac or another device with LocalVault',
                    onTap: () => Navigator.of(ctx).pop(SignInChoice.scanQr),
                  ),
                  Padding(
                    padding: const EdgeInsets.symmetric(vertical: 14),
                    child: Row(
                      children: [
                        Expanded(child: Divider(color: scheme.outlineVariant)),
                        Padding(
                          padding: const EdgeInsets.symmetric(horizontal: 14),
                          child: Text(
                            isFrench ? 'ou' : 'or',
                            style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13.5),
                          ),
                        ),
                        Expanded(child: Divider(color: scheme.outlineVariant)),
                      ],
                    ),
                  ),
                  _SignInOptionTile(
                    icon: Icons.edit_note_rounded,
                    badgeColor: isDark ? const Color(0xFF2D313B) : const Color(0xFFE2E6EE),
                    iconColor: scheme.onSurfaceVariant,
                    title: isFrench ? 'Coller le code de connexion' : 'Paste pairing code',
                    subtitle: isFrench ? 'Copié depuis Réglages > Appareillage sur votre Mac' : 'Copy the code from the pairing settings on your Mac',
                    onTap: () => Navigator.of(ctx).pop(SignInChoice.pasteCode),
                  ),
                ],
              ),
            ),
          ],
        ),
      );
    },
  );
}

class _SignInOptionTile extends StatelessWidget {
  final IconData icon;
  final Color badgeColor;
  final Color iconColor;
  final String title;
  final String subtitle;
  final VoidCallback onTap;

  const _SignInOptionTile({
    required this.icon,
    required this.badgeColor,
    required this.iconColor,
    required this.title,
    required this.subtitle,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Card(
      child: InkWell(
        borderRadius: BorderRadius.circular(16),
        onTap: onTap,
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 14),
          child: Row(
            children: [
              Container(
                width: 42,
                height: 42,
                decoration: BoxDecoration(
                  color: badgeColor,
                  borderRadius: BorderRadius.circular(11),
                ),
                child: Icon(icon, color: iconColor, size: 22),
              ),
              const SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(title, style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 15.5)),
                    const SizedBox(height: 2),
                    Text(
                      subtitle,
                      style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              Icon(Icons.chevron_right_rounded, color: scheme.onSurfaceVariant),
            ],
          ),
        ),
      ),
    );
  }
}

/// Post-connect screen: "Déverrouillez plus facilement" (Face ID toggle).
class BiometricSetupScreen extends StatefulWidget {
  final String masterPassword;
  final VoidCallback onContinue;

  const BiometricSetupScreen({
    super.key,
    required this.masterPassword,
    required this.onContinue,
  });

  @override
  State<BiometricSetupScreen> createState() => _BiometricSetupScreenState();
}

class _BiometricSetupScreenState extends State<BiometricSetupScreen> {
  bool _enabled = true;
  bool _saving = false;

  Future<void> _save() async {
    setState(() => _saving = true);
    if (_enabled) {
      await BiometricStore.saveSecret(widget.masterPassword);
    } else {
      await BiometricStore.clearSecret(disablePreference: true);
    }
    if (mounted) widget.onContinue();
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(24, 28, 24, 20),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const SizedBox(height: 16),
              Center(
                child: Container(
                  width: 84,
                  height: 84,
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: [const Color(0xFFFFD369), scheme.primary],
                    ),
                    borderRadius: BorderRadius.circular(22),
                  ),
                  child: const Icon(Icons.face_rounded, size: 46, color: Colors.white),
                ),
              ),
              const SizedBox(height: 28),
              Text(
                'Déverrouillez\nplus facilement',
                style: Theme.of(context).textTheme.headlineMedium?.copyWith(
                      fontWeight: FontWeight.w800,
                      height: 1.15,
                    ),
              ),
              const SizedBox(height: 12),
              Text(
                'Déverrouillez facilement LocalVault avec votre appareil au lieu de saisir votre mot de passe à chaque ouverture.',
                style: TextStyle(fontSize: 15, height: 1.4, color: scheme.onSurfaceVariant),
              ),
              const SizedBox(height: 24),
              Card(
                child: SwitchListTile.adaptive(
                  title: const Text('Face ID / Biométrie', style: TextStyle(fontWeight: FontWeight.w600)),
                  value: _enabled,
                  onChanged: _saving ? null : (v) => setState(() => _enabled = v),
                ),
              ),
              const Spacer(),
              FilledButton(
                onPressed: _saving ? null : _save,
                child: _saving
                    ? const SizedBox(
                        width: 18,
                        height: 18,
                        child: CircularProgressIndicator(strokeWidth: 2, color: Colors.white),
                      )
                    : const Text('Continuer', style: TextStyle(fontSize: 16, fontWeight: FontWeight.w600)),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

/// Lock policy picker: "Déverrouillage plus rapide" (Équilibré vs Strict).
class LockPolicyScreen extends StatefulWidget {
  final LockPolicy initialPolicy;
  final bool standalone;
  final ValueChanged<LockPolicy> onSaved;

  const LockPolicyScreen({
    super.key,
    required this.initialPolicy,
    required this.onSaved,
    this.standalone = true,
  });

  @override
  State<LockPolicyScreen> createState() => _LockPolicyScreenState();
}

class _LockPolicyScreenState extends State<LockPolicyScreen> {
  late LockPolicy _selected;

  @override
  void initState() {
    super.initState();
    _selected = widget.initialPolicy;
  }

  Future<void> _apply(LockPolicy policy) async {
    await BiometricStore.saveLockPolicy(policy);
    if (!mounted) return;
    widget.onSaved(policy);
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return Scaffold(
      appBar: widget.standalone
          ? AppBar(title: const Text('Déverrouillage plus rapide', style: TextStyle(fontWeight: FontWeight.w700)))
          : null,
      body: SafeArea(
        child: Padding(
          padding: const EdgeInsets.fromLTRB(22, 18, 22, 20),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Center(
                child: Container(
                  width: 76,
                  height: 76,
                  decoration: BoxDecoration(
                    color: scheme.primary.withValues(alpha: 0.14),
                    shape: BoxShape.circle,
                  ),
                  child: Icon(Icons.lock_clock_rounded, size: 40, color: scheme.primary),
                ),
              ),
              const SizedBox(height: 22),
              Text(
                'Choisissez votre méthode préférée pour déverrouiller LocalVault',
                style: Theme.of(context).textTheme.titleLarge?.copyWith(fontWeight: FontWeight.w800),
              ),
              const SizedBox(height: 18),
              _PolicyCard(
                title: 'Équilibré',
                subtitle: 'LocalVault reste déverrouillé pendant 10 minutes d\'inactivité avant de demander Face ID ou votre mot de passe.',
                selected: _selected == LockPolicy.balanced,
                onTap: () => setState(() => _selected = LockPolicy.balanced),
              ),
              const SizedBox(height: 12),
              _PolicyCard(
                title: 'Strict',
                subtitle: 'LocalVault se verrouille immédiatement dès que vous quittez l\'application.',
                selected: _selected == LockPolicy.strict,
                onTap: () => setState(() => _selected = LockPolicy.strict),
              ),
              const Spacer(),
              FilledButton(
                onPressed: () => _apply(_selected),
                child: const Text('Mettre à jour les paramètres', style: TextStyle(fontWeight: FontWeight.w600)),
              ),
              const SizedBox(height: 10),
              OutlinedButton(
                onPressed: () => _apply(widget.initialPolicy),
                child: const Text('Conserver les paramètres actuels'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class _PolicyCard extends StatelessWidget {
  final String title;
  final String subtitle;
  final bool selected;
  final VoidCallback onTap;

  const _PolicyCard({
    required this.title,
    required this.subtitle,
    required this.selected,
    required this.onTap,
  });

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    return InkWell(
      borderRadius: BorderRadius.circular(16),
      onTap: onTap,
      child: Container(
        padding: const EdgeInsets.all(16),
        decoration: BoxDecoration(
          color: selected ? scheme.primary.withValues(alpha: 0.09) : Theme.of(context).cardTheme.color,
          borderRadius: BorderRadius.circular(16),
          border: Border.all(
            color: selected ? scheme.primary : scheme.outlineVariant,
            width: selected ? 1.5 : 1,
          ),
        ),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(title, style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 16)),
                  const SizedBox(height: 6),
                  Text(subtitle, style: TextStyle(fontSize: 13.5, color: scheme.onSurfaceVariant, height: 1.35)),
                ],
              ),
            ),
            const SizedBox(width: 10),
            Icon(
              selected ? Icons.check_circle_rounded : Icons.radio_button_unchecked_rounded,
              color: selected ? scheme.primary : scheme.onSurfaceVariant,
            ),
          ],
        ),
      ),
    );
  }
}

/// Interactive iOS AutoFill activation & test screen.
class AutofillSetupScreen extends StatefulWidget {
  final VoidCallback? onDone;

  const AutofillSetupScreen({super.key, this.onDone});

  @override
  State<AutofillSetupScreen> createState() => _AutofillSetupScreenState();
}

class _AutofillSetupScreenState extends State<AutofillSetupScreen> with WidgetsBindingObserver {
  bool _loading = true;
  bool _requesting = false;
  bool _enabled = false;
  int _indexedCount = 0;
  final _testUserCtrl = TextEditingController();
  final _testPassCtrl = TextEditingController();

  @override
  void initState() {
    super.initState();
    WidgetsBinding.instance.addObserver(this);
    _checkStatus();
  }

  @override
  void dispose() {
    WidgetsBinding.instance.removeObserver(this);
    _testUserCtrl.dispose();
    _testPassCtrl.dispose();
    super.dispose();
  }

  @override
  void didChangeAppLifecycleState(AppLifecycleState state) {
    if (state == AppLifecycleState.resumed) {
      _checkStatus();
    }
  }

  Future<void> _checkStatus() async {
    final enabled = await AutofillBridge.isEnabled();
    final synced = await AutofillBridge.syncFromVault();
    if (!mounted) return;
    setState(() {
      _enabled = enabled;
      _indexedCount = synced;
      _loading = false;
    });
  }

  Future<void> _requestEnable() async {
    if (_requesting) return;
    setState(() => _requesting = true);
    try {
      await AutofillBridge.requestEnable();
      await _checkStatus();
    } finally {
      if (mounted) {
        setState(() => _requesting = false);
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final filledDemo = _testUserCtrl.text.isNotEmpty || _testPassCtrl.text.isNotEmpty;

    return Scaffold(
      appBar: AppBar(
        title: const Text('Remplissage automatique', style: TextStyle(fontWeight: FontWeight.w700)),
      ),
      body: SafeArea(
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(22, 16, 22, 24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Center(
                child: Container(
                  width: 78,
                  height: 78,
                  decoration: BoxDecoration(
                    color: (_enabled ? Colors.green : scheme.primary).withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(22),
                  ),
                  child: Icon(
                    _enabled ? Icons.verified_rounded : Icons.password_rounded,
                    size: 40,
                    color: _enabled ? Colors.green.shade700 : scheme.primary,
                  ),
                ),
              ),
              const SizedBox(height: 18),
              Text(
                _enabled
                    ? 'Le remplissage automatique est activé'
                    : 'Activez le remplissage automatique iOS',
                style: Theme.of(context).textTheme.headlineSmall?.copyWith(fontWeight: FontWeight.w800),
              ),
              const SizedBox(height: 12),
              if (_loading)
                const Center(child: Padding(padding: EdgeInsets.all(12), child: CircularProgressIndicator()))
              else if (_enabled)
                Container(
                  padding: const EdgeInsets.all(14),
                  decoration: BoxDecoration(
                    color: Colors.green.withValues(alpha: 0.12),
                    borderRadius: BorderRadius.circular(14),
                    border: Border.all(color: Colors.green.withValues(alpha: 0.45)),
                  ),
                  child: Row(
                    children: [
                      Icon(Icons.check_circle_rounded, color: Colors.green.shade700),
                      const SizedBox(width: 10),
                      Expanded(
                        child: Text(
                          'LocalVault est actif dans iOS ($_indexedCount identifiant(s) prêt(s) dans Safari et vos apps).',
                          style: const TextStyle(fontSize: 13.5, fontWeight: FontWeight.w500),
                        ),
                      ),
                    ],
                  ),
                )
              else ...[
                Card(
                  child: Padding(
                    padding: const EdgeInsets.all(16),
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const Text('Comment l\'activer sur votre appareil :', style: TextStyle(fontWeight: FontWeight.w700)),
                        const SizedBox(height: 10),
                        Text(
                          '1. Ouvrez Réglages iOS > Général > Remplissage automatique et mots de passe.\n'
                          '2. Activez « Remplissage automatique des mots de passe et clés ».\n'
                          '3. Cochez LocalVault dans la liste des fournisseurs.',
                          style: TextStyle(fontSize: 14, height: 1.5, color: scheme.onSurfaceVariant),
                        ),
                      ],
                    ),
                  ),
                ),
                const SizedBox(height: 14),
                FilledButton.icon(
                  onPressed: _requesting ? null : _requestEnable,
                  icon: _requesting
                      ? const SizedBox(
                          width: 16,
                          height: 16,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : const Icon(Icons.verified_user_rounded),
                  label: const Text('Activer le remplissage automatique'),
                ),
                const SizedBox(height: 10),
                OutlinedButton.icon(
                  onPressed: () async {
                    await AutofillBridge.openSystemSettings();
                  },
                  icon: const Icon(Icons.settings_rounded),
                  label: const Text('Ouvrir Réglages > Remplissage automatique'),
                ),
              ],
              const SizedBox(height: 22),
              Card(
                child: Padding(
                  padding: const EdgeInsets.all(16),
                  child: AutofillGroup(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        Row(
                          children: [
                            Icon(Icons.language_rounded, color: scheme.primary),
                            const SizedBox(width: 8),
                            const Text(
                              'Essayer le remplissage ici',
                              style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15),
                            ),
                          ],
                        ),
                        const SizedBox(height: 6),
                        Text(
                          'Touchez un champ ci-dessous puis « Mots de passe » au-dessus du clavier iOS.',
                          style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                        ),
                        const SizedBox(height: 12),
                        TextField(
                          controller: _testUserCtrl,
                          autofillHints: const [AutofillHints.username],
                          decoration: const InputDecoration(labelText: 'Nom d\'utilisateur'),
                          onChanged: (_) => setState(() {}),
                        ),
                        const SizedBox(height: 10),
                        TextField(
                          controller: _testPassCtrl,
                          obscureText: true,
                          autofillHints: const [AutofillHints.password],
                          decoration: const InputDecoration(labelText: 'Mot de passe'),
                          onChanged: (_) => setState(() {}),
                        ),
                        if (filledDemo) ...[
                          const SizedBox(height: 10),
                          Text(
                            'Rempli automatiquement depuis LocalVault !',
                            style: TextStyle(color: Colors.green.shade700, fontWeight: FontWeight.w600, fontSize: 13),
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
              ),
              const SizedBox(height: 20),
              OutlinedButton(
                onPressed: widget.onDone ?? () => Navigator.of(context).pop(),
                child: Text(widget.onDone != null ? 'Continuer' : 'Fermer'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

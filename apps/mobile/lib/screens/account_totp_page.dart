import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart';
import 'package:qr_flutter/qr_flutter.dart';

/// Links the account to an authenticator app. [mandatory]: shown after unlocking an account that
/// has no code yet, and it cannot be closed. [replacing]: moves an existing code to another app.
class AccountTotpPage extends StatefulWidget {
  final bool mandatory;
  final bool replacing;

  const AccountTotpPage({super.key, this.mandatory = false, this.replacing = false});

  @override
  State<AccountTotpPage> createState() => _AccountTotpPageState();
}

class _AccountTotpPageState extends State<AccountTotpPage> {
  final _password = TextEditingController();
  final _currentCode = TextEditingController();
  final _code = TextEditingController();
  MobileTotpSetup? _setup;
  String _error = '';
  bool _busy = false;

  @override
  void initState() {
    super.initState();
    _begin();
    // A phone just added to the account receives its code from the other devices.
    if (widget.mandatory) unawaited(_syncFirst(quiet: true));
  }

  @override
  void dispose() {
    _password.dispose();
    _currentCode.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _begin() async {
    try {
      final setup = await beginAccountTotp();
      if (mounted) setState(() => _setup = setup);
    } catch (err) {
      if (mounted) setState(() => _error = err.toString());
    }
  }

  /// Another device may already hold the account's code: it arrives here by syncing. [quiet]: the
  /// automatic try when the page opens, which reports nothing when nothing arrives.
  Future<void> _syncFirst({bool quiet = false}) async {
    setState(() {
      _busy = true;
      _error = '';
    });
    try {
      await syncNow();
      if (await accountTotpEnabled()) {
        if (mounted) Navigator.of(context).pop(true);
        return;
      }
      if (mounted) {
        setState(() {
          _busy = false;
          if (!quiet) {
            _error = 'Aucune double authentification reçue de vos autres appareils. Activez-la ici.';
          }
        });
      }
    } catch (err) {
      if (mounted) {
        setState(() {
          _busy = false;
          if (!quiet) _error = err.toString();
        });
      }
    }
  }

  Future<void> _confirm() async {
    final setup = _setup;
    if (setup == null || _busy) return;
    final digits = _code.text.replaceAll(RegExp(r'\D'), '');
    final currentDigits = _currentCode.text.replaceAll(RegExp(r'\D'), '');
    if (_password.text.isEmpty) {
      setState(() => _error = 'Saisissez votre mot de passe maître.');
      return;
    }
    if (widget.replacing && currentDigits.length != 6) {
      setState(() => _error = 'Saisissez le code à 6 chiffres de l\'ancienne application.');
      return;
    }
    if (digits.length != 6) {
      setState(() => _error = 'Saisissez le code à 6 chiffres de votre application.');
      return;
    }
    setState(() {
      _busy = true;
      _error = '';
    });
    try {
      if (widget.replacing) {
        await replaceAccountTotp(
          currentPassword: _password.text,
          currentCode: currentDigits,
          secret: setup.secret,
          code: digits,
        );
      } else {
        // Another device may already hold the account's code: fetch it first, never replace it.
        try {
          await syncNow();
        } catch (_) {
          // Offline: enabling goes on; a code this phone already holds is still never replaced.
        }
        if (await accountTotpEnabled()) {
          if (mounted) Navigator.of(context).pop(true);
          return;
        }
        await enableAccountTotp(currentPassword: _password.text, secret: setup.secret, code: digits);
      }
      if (mounted) Navigator.of(context).pop(true);
    } catch (err) {
      if (mounted) {
        setState(() {
          _busy = false;
          _error = err.toString();
        });
      }
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final setup = _setup;
    return PopScope(
      canPop: !widget.mandatory,
      child: Scaffold(
        appBar: AppBar(
          automaticallyImplyLeading: !widget.mandatory,
          title: Text(widget.replacing ? 'Changer d\'application 2FA' : 'Double authentification'),
        ),
        body: ListView(
          padding: const EdgeInsets.fromLTRB(20, 12, 20, 32),
          children: [
            if (widget.mandatory) ...[
              Text(
                'Chaque compte LocalVault est protégé par un code à 6 chiffres venu d\'une autre application. Il est demandé pour ajouter un appareil, gérer les coffres partagés et ouvrir le compte sur un nouvel appareil.',
                style: TextStyle(color: scheme.onSurface),
              ),
              const SizedBox(height: 12),
              OutlinedButton.icon(
                onPressed: _busy ? null : _syncFirst,
                icon: const Icon(Icons.sync_rounded, size: 18),
                label: const Text('Déjà activée sur un autre appareil ? Synchroniser'),
              ),
              const SizedBox(height: 16),
            ],
            Text(
              widget.replacing
                  ? 'Scannez ce QR code avec votre nouvelle application d\'authentification, jamais avec LocalVault. Le changement vaut pour tous vos appareils.'
                  : widget.mandatory
                      ? 'Scannez ce QR code avec une autre application d\'authentification, comme Google Authenticator, jamais avec LocalVault : ce code protège LocalVault lui-même.'
                      : 'Scannez ce QR code avec une autre application d\'authentification, comme Google Authenticator, jamais avec LocalVault : ce code protège LocalVault lui-même. Il protégera l\'ajout d\'appareils et la gestion des coffres partagés, sur tous vos appareils.',
              style: TextStyle(color: scheme.onSurfaceVariant),
            ),
            const SizedBox(height: 20),
            if (setup == null && _error.isEmpty)
              const Center(child: CircularProgressIndicator())
            else if (setup != null) ...[
              Center(
                child: Container(
                  padding: const EdgeInsets.all(12),
                  decoration: BoxDecoration(color: Colors.white, borderRadius: BorderRadius.circular(14)),
                  child: QrImageView(data: setup.otpauthUri, version: QrVersions.auto, size: 190),
                ),
              ),
              const SizedBox(height: 8),
              Center(
                child: TextButton.icon(
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: setup.otpauthUri));
                    if (!context.mounted) return;
                    ScaffoldMessenger.of(context).showSnackBar(
                      const SnackBar(content: Text('Lien copié : collez-le dans votre application d\'authentification.')),
                    );
                  },
                  icon: const Icon(Icons.copy_rounded, size: 16),
                  label: const Text('Copier le lien'),
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _password,
                obscureText: true,
                autofillHints: const [AutofillHints.password],
                decoration: const InputDecoration(labelText: 'Mot de passe maître'),
              ),
              if (widget.replacing) ...[
                const SizedBox(height: 12),
                TextField(
                  controller: _currentCode,
                  keyboardType: TextInputType.number,
                  autofillHints: const [AutofillHints.oneTimeCode],
                  maxLength: 6,
                  decoration: const InputDecoration(labelText: 'Code de l\'ancienne application', counterText: ''),
                ),
              ],
              const SizedBox(height: 12),
              TextField(
                controller: _code,
                keyboardType: TextInputType.number,
                autofillHints: const [AutofillHints.oneTimeCode],
                maxLength: 6,
                decoration: InputDecoration(
                  labelText: widget.replacing ? 'Code de la nouvelle application' : 'Code à 6 chiffres',
                  counterText: '',
                ),
                onSubmitted: (_) => _confirm(),
              ),
              const SizedBox(height: 16),
              FilledButton(
                onPressed: _busy ? null : _confirm,
                child: Text(
                  _busy
                      ? 'Patientez…'
                      : widget.replacing
                          ? 'Changer d\'application'
                          : 'Activer',
                ),
              ),
            ],
            if (_error.isNotEmpty) ...[
              const SizedBox(height: 12),
              Text(_error, style: TextStyle(color: scheme.error)),
            ],
          ],
        ),
      ),
    );
  }
}

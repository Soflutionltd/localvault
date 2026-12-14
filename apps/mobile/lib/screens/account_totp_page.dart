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
  MobileTotpContext? _context;
  String _error = '';
  String _setupError = '';
  String _contextError = '';
  String _searchStatus = '';
  bool _closed = false;
  bool _busy = false;
  bool _searching = false;

  /// The person said their other devices are gone: a new code may be set here, which replaces
  /// the one those devices hold.
  bool _otherDevicesGone = false;

  static const _searchTimeout = Duration(seconds: 20);

  @override
  void initState() {
    super.initState();
    _begin();
    unawaited(_loadContext());
  }

  Future<void> _loadContext() async {
    if (mounted && _contextError.isNotEmpty) setState(() => _contextError = '');
    try {
      final context = await accountTotpContext();
      if (!mounted) return;
      setState(() => _context = context);
      // A phone added to the account receives its code from the person's other devices.
      if (!widget.replacing && context.otherDevices > 0) unawaited(_syncFirst(quiet: true));
    } catch (err) {
      // Without it, the page cannot tell whether a code already exists elsewhere: no new code
      // is offered until it loads.
      if (mounted) setState(() => _contextError = err.toString());
    }
  }

  /// The account may already have a code on another of the person's devices: a new one is then
  /// set only once they say those devices are gone, never by default.
  bool get _mustFetchFirst =>
      !widget.replacing && (_context?.otherDevices ?? 0) > 0 && !_otherDevicesGone;

  @override
  void dispose() {
    _password.dispose();
    _currentCode.dispose();
    _code.dispose();
    super.dispose();
  }

  Future<void> _begin() async {
    if (mounted && _setupError.isNotEmpty) setState(() => _setupError = '');
    try {
      final setup = await beginAccountTotp();
      if (mounted) setState(() => _setup = setup);
    } catch (err) {
      if (mounted) setState(() => _setupError = err.toString());
    }
  }

  /// Closes the page once, whichever of the searches finds the account's code first.
  void _close() {
    if (_closed || !mounted) return;
    _closed = true;
    Navigator.of(context).pop(true);
  }

  /// Another device may already hold the account's code: it arrives here by syncing. [quiet]: the
  /// automatic try when the page opens, which says it is searching but reports no failure.
  Future<void> _syncFirst({bool quiet = false}) async {
    if (_searching) return;
    setState(() {
      _searching = true;
      _error = '';
      _searchStatus = 'Recherche de vos autres appareils…';
    });
    try {
      final sync = syncNow();
      // The search goes on past the timeout: a code that arrives later still closes the page.
      unawaited(sync.then((_) async {
        if (mounted && await accountTotpEnabled()) _close();
      }).catchError((Object _) {}));
      await sync.timeout(_searchTimeout);
      if (await accountTotpEnabled()) {
        _close();
        return;
      }
      if (mounted) {
        setState(() {
          _searching = false;
          _searchStatus = quiet
              ? ''
              : 'Aucune double authentification trouvée sur vos autres appareils. Si c\'est la première fois, créez un nouveau code ici.';
        });
      }
    } on TimeoutException {
      if (mounted) {
        setState(() {
          _searching = false;
          _searchStatus = quiet
              ? ''
              : 'Aucun appareil n\'a répondu. Sur votre autre appareil, ouvrez LocalVault et déverrouillez-le, puis réessayez.';
        });
      }
    } catch (err) {
      if (mounted) {
        setState(() {
          _searching = false;
          _searchStatus = '';
          if (!quiet) _error = err.toString();
        });
      }
    }
  }

  Future<void> _confirmOtherDevicesGone() async {
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (dialogContext) => AlertDialog(
        title: const Text('Créer un nouveau code ?'),
        content: const Text(
          'Si votre autre appareil a déjà une double authentification, ce nouveau code la remplacera sur tous vos appareils, et l\'ancien code de votre application d\'authentification ne fonctionnera plus.',
        ),
        actions: [
          TextButton(onPressed: () => Navigator.of(dialogContext).pop(false), child: const Text('Annuler')),
          FilledButton(onPressed: () => Navigator.of(dialogContext).pop(true), child: const Text('Créer un nouveau code')),
        ],
      ),
    );
    if (confirmed == true && mounted) setState(() => _otherDevicesGone = true);
  }

  Future<void> _confirm() async {
    final setup = _setup;
    if (setup == null || _busy || _mustFetchFirst) return;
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
          await syncNow().timeout(_searchTimeout);
        } catch (_) {
          // Offline or no answer: enabling goes on; a code this phone already holds is still
          // never replaced.
        }
        if (await accountTotpEnabled()) {
          _close();
          return;
        }
        await enableAccountTotp(currentPassword: _password.text, secret: setup.secret, code: digits);
      }
      _close();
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
    final accountContext = _context;
    final mustFetchFirst = _mustFetchFirst;
    final accountName = accountContext?.accountName ?? '';
    final accountEmail = accountContext?.accountEmail ?? '';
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
            if (accountName.isNotEmpty || accountEmail.isNotEmpty) ...[
              Container(
                padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
                decoration: BoxDecoration(
                  color: scheme.surfaceContainerHighest,
                  borderRadius: BorderRadius.circular(12),
                ),
                child: Row(
                  children: [
                    Icon(Icons.account_circle_outlined, color: scheme.onSurfaceVariant),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            accountName.isNotEmpty ? accountName : accountEmail,
                            style: TextStyle(color: scheme.onSurface, fontWeight: FontWeight.w600),
                            overflow: TextOverflow.ellipsis,
                          ),
                          if (accountName.isNotEmpty && accountEmail.isNotEmpty)
                            Text(
                              accountEmail,
                              style: TextStyle(color: scheme.onSurfaceVariant, fontSize: 13),
                              overflow: TextOverflow.ellipsis,
                            ),
                        ],
                      ),
                    ),
                  ],
                ),
              ),
              const SizedBox(height: 16),
            ],
            if (widget.mandatory) ...[
              Text(
                'Chaque compte LocalVault est protégé par un code à 6 chiffres venu d\'une autre application. Il est demandé pour ajouter un appareil, gérer les coffres partagés et ouvrir le compte sur un nouvel appareil.',
                style: TextStyle(color: scheme.onSurface),
              ),
              const SizedBox(height: 16),
            ],
            if (_contextError.isNotEmpty) ...[
              Text(_contextError, style: TextStyle(color: scheme.error)),
              const SizedBox(height: 12),
              FilledButton(onPressed: _loadContext, child: const Text('Réessayer')),
            ] else if (accountContext == null)
              const Center(child: CircularProgressIndicator())
            else if (mustFetchFirst) ...[
              Text(
                'Ce compte est déjà ouvert sur un autre de vos appareils, où la double authentification est peut-être déjà activée. Sur cet appareil, ouvrez LocalVault et déverrouillez-le, puis récupérez-la ici.',
                style: TextStyle(color: scheme.onSurfaceVariant),
              ),
              const SizedBox(height: 16),
              FilledButton.icon(
                onPressed: _searching ? null : () => _syncFirst(),
                icon: _searching
                    ? const SizedBox(width: 16, height: 16, child: CircularProgressIndicator(strokeWidth: 2))
                    : const Icon(Icons.sync_rounded, size: 18),
                label: Text(_searching ? 'Recherche en cours…' : 'Récupérer la double authentification'),
              ),
              if (_searchStatus.isNotEmpty) ...[
                const SizedBox(height: 10),
                Text(_searchStatus, style: TextStyle(color: scheme.onSurfaceVariant)),
              ],
              const SizedBox(height: 8),
              Center(
                child: TextButton(
                  onPressed: _searching ? null : _confirmOtherDevicesGone,
                  child: const Text('Créer un nouveau code ici'),
                ),
              ),
            ] else ...[
              if (widget.mandatory) ...[
                Text(
                  (_context?.otherDevices ?? 0) == 0
                      ? 'Première fois ? Activez la double authentification.'
                      : 'Activez la double authentification.',
                  style: TextStyle(color: scheme.onSurface, fontWeight: FontWeight.w600),
                ),
                const SizedBox(height: 8),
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
              if (_setupError.isNotEmpty) ...[
                Text(_setupError, style: TextStyle(color: scheme.error)),
                const SizedBox(height: 12),
                FilledButton(onPressed: _begin, child: const Text('Réessayer')),
              ] else if (setup == null)
                const Center(child: CircularProgressIndicator())
              else ...[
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
                  decoration: const InputDecoration(
                    labelText: 'Mot de passe maître',
                    helperText: 'Pour confirmer que c\'est bien vous.',
                  ),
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

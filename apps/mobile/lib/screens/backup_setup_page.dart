import 'package:material_ui/material_ui.dart';
import 'package:mobile/services/biometric_store.dart';
import 'package:mobile/widgets/new_device_code.dart';

String _text(String english, String french) =>
    WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'fr'
    ? french
    : english;

enum BackupChoice { files, icloud, later }

/// Only the optional location choice may yield to an incoming transfer.
/// Never dismiss recovery, verification, or a save the user already started.
class OptionalBackupPrompt {
  Route<void>? _route;
  bool _saving = false;
  bool _deferred = false;

  void deferForTransfer() {
    _deferred = true;
    final route = _route;
    if (!_saving && route != null && route.isCurrent) {
      route.navigator!.pop();
    }
  }

  Future<void> show(
    BuildContext context, {
    required Future<bool> Function() hasTransfer,
    required Future<bool> Function() icloudAvailable,
    required Future<bool> Function(BackupChoice) choose,
  }) async {
    if (await hasTransfer() || _deferred || !context.mounted) return;
    final available = icloudAvailable();
    Object? deferredError;
    final route = MaterialPageRoute<void>(
      builder: (_) => BackupSetupPage(
        icloudAvailable: available,
        choose: (choice) async {
          _saving = true;
          try {
            return await choose(choice) || _deferred;
          } catch (error) {
            if (!_deferred) rethrow;
            // The page is closing. Report the failure to its caller instead.
            deferredError = error;
            return true;
          } finally {
            _saving = false;
          }
        },
      ),
    );
    _route = route;
    try {
      await Navigator.of(context).push(route);
      if (deferredError != null) throw deferredError!;
    } finally {
      _route = null;
    }
  }
}

class BackupSetupPage extends StatefulWidget {
  final Future<bool> icloudAvailable;
  final Future<bool> Function(BackupChoice) choose;

  const BackupSetupPage({
    super.key,
    required this.icloudAvailable,
    required this.choose,
  });

  @override
  State<BackupSetupPage> createState() => _BackupSetupPageState();
}

class _BackupSetupPageState extends State<BackupSetupPage> {
  bool _busy = false;
  String? _error;

  Future<void> _select(BackupChoice choice) async {
    if (_busy) return;
    setState(() {
      _busy = true;
      _error = null;
    });
    try {
      final done = await widget.choose(choice);
      if (mounted && done) Navigator.of(context).pop();
    } catch (error) {
      if (mounted) setState(() => _error = deviceUnlockError(error));
    } finally {
      if (mounted) setState(() => _busy = false);
    }
  }

  Widget _option(
    BackupChoice choice,
    IconData icon,
    String title,
    String detail,
  ) {
    final theme = Theme.of(context);
    return Card(
      clipBehavior: Clip.antiAlias,
      child: ListTile(
        enabled: !_busy,
        contentPadding: const EdgeInsets.symmetric(horizontal: 16, vertical: 8),
        leading: Icon(icon, color: theme.colorScheme.primary),
        title: Text(title, style: const TextStyle(fontWeight: FontWeight.w600)),
        subtitle: Text(detail),
        trailing: const Icon(Icons.chevron_right_rounded),
        onTap: _busy ? null : () => _select(choice),
      ),
    );
  }

  @override
  Widget build(BuildContext context) => ProtectionPage(
    title: _text('Backup', 'Sauvegarde'),
    icon: Icons.folder_copy_outlined,
    heading: _text('Back up your vaults', 'Sauvegarder vos coffres'),
    description: _text(
      'Your backup is encrypted. Keep your recovery code in a separate place.',
      'Votre sauvegarde est chiffrée. Conservez votre code de secours à part.',
    ),
    children: [
      _option(
        BackupChoice.files,
        Icons.folder_outlined,
        _text('Save a copy', 'Enregistrer une copie'),
        _text(
          'Choose a location in Files.',
          'Choisissez un emplacement dans Fichiers.',
        ),
      ),
      FutureBuilder<bool>(
        future: widget.icloudAvailable,
        builder: (_, snapshot) => snapshot.data == true
            ? Padding(
                padding: const EdgeInsets.only(top: 12),
                child: _option(
                  BackupChoice.icloud,
                  Icons.cloud_outlined,
                  'iCloud Drive',
                  _text('Back up automatically.', 'Sauvegarde automatique.'),
                ),
              )
            : const SizedBox.shrink(),
      ),
      const SizedBox(height: 20),
      if (_error != null)
        Semantics(
          liveRegion: true,
          child: Text(
            _error!,
            style: TextStyle(color: Theme.of(context).colorScheme.error),
          ),
        ),
      if (_busy)
        const Center(child: CircularProgressIndicator.adaptive())
      else
        TextButton(
          onPressed: () => _select(BackupChoice.later),
          child: Text(_text('Not now', 'Plus tard')),
        ),
    ],
  );
}

/// The recovery secret is shown once and is never persisted for onboarding.
class ResumeRecoveryPage extends StatelessWidget {
  const ResumeRecoveryPage({super.key});

  @override
  Widget build(BuildContext context) => ProtectionPage(
    title: _text('Recovery code', 'Code de secours'),
    icon: Icons.key_rounded,
    heading: _text('Did you save your code?', 'Avez-vous noté votre code ?'),
    description: _text(
      'Your recovery code cannot be shown again. If you did not save it, you can replace it. The previous code will stop working.',
      'Votre code de secours ne peut plus être affiché. Si vous ne l’avez pas noté, vous pouvez le remplacer. L’ancien code ne fonctionnera plus.',
    ),
    children: [
      FilledButton(
        onPressed: () => Navigator.pop(context, true),
        child: Text(
          _text('I saved my code', 'J’ai noté mon code'),
          textAlign: TextAlign.center,
        ),
      ),
      const SizedBox(height: 12),
      OutlinedButton(
        onPressed: () => Navigator.pop(context, false),
        child: Text(
          _text('Replace my code', 'Remplacer mon code'),
          textAlign: TextAlign.center,
        ),
      ),
    ],
  );
}

class RecoveryCodePage extends StatelessWidget {
  final String code;

  const RecoveryCodePage({super.key, required this.code});

  @override
  Widget build(BuildContext context) => ProtectionPage(
    title: _text('Recovery code', 'Code de secours'),
    icon: Icons.key_rounded,
    heading: _text('Keep this code safe', 'Conservez ce code en lieu sûr'),
    description: _text(
      'Use this code to reset your password. Keep it offline, separate from your backup.',
      'Ce code permet de réinitialiser votre mot de passe. Gardez-le hors ligne, à part de votre sauvegarde.',
    ),
    children: [
      Card(
        child: Padding(
          padding: const EdgeInsets.all(16),
          child: SelectableText(
            code,
            style: const TextStyle(
              fontFamily: 'monospace',
              fontWeight: FontWeight.w600,
            ),
          ),
        ),
      ),
      const SizedBox(height: 20),
      FilledButton(
        onPressed: () => Navigator.pop(context, true),
        child: Text(
          _text('I saved my code', 'J’ai noté mon code'),
          textAlign: TextAlign.center,
        ),
      ),
      const SizedBox(height: 12),
      TextButton.icon(
        onPressed: () async {
          String message;
          try {
            await BiometricStore.copySecretWithAutoClear(code);
            message = _text('Code copied.', 'Code copié.');
          } catch (_) {
            message = _text(
              'Could not copy the code.',
              'Impossible de copier le code.',
            );
          }
          if (context.mounted) {
            ScaffoldMessenger.of(context)
                .showSnackBar(SnackBar(content: Text(message)));
          }
        },
        icon: const Icon(Icons.copy_rounded),
        label: Text(_text('Copy code', 'Copier le code')),
      ),
    ],
  );
}

class ProtectionPage extends StatelessWidget {
  final String title;
  final IconData icon;
  final String heading;
  final String description;
  final List<Widget> children;

  const ProtectionPage({
    super.key,
    required this.title,
    required this.icon,
    required this.heading,
    required this.description,
    required this.children,
  });

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return PopScope(
      canPop: false,
      child: Scaffold(
        appBar: AppBar(automaticallyImplyLeading: false, title: Text(title)),
        body: SafeArea(
          child: ListView(
            padding: const EdgeInsets.fromLTRB(24, 28, 24, 20),
            children: [
              Center(
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 420),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Align(
                        alignment: AlignmentDirectional.centerStart,
                        child: Icon(
                          icon,
                          size: 38,
                          color: theme.colorScheme.primary,
                        ),
                      ),
                      const SizedBox(height: 20),
                      Text(
                        heading,
                        style: theme.textTheme.headlineSmall?.copyWith(
                          fontWeight: FontWeight.w700,
                        ),
                      ),
                      const SizedBox(height: 10),
                      Text(
                        description,
                        style: theme.textTheme.bodyLarge?.copyWith(
                          color: theme.colorScheme.onSurfaceVariant,
                        ),
                      ),
                      const SizedBox(height: 24),
                      ...children,
                    ],
                  ),
                ),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

import 'package:flutter/services.dart';
import 'activity_labels.dart';
import 'package:material_ui/material_ui.dart';
import 'package:mobile/src/rust/api/vault.dart';

/// Format a Unix timestamp in seconds or milliseconds into a concise French relative string.
String formatRelativeFrench(int ts, {bool isMillis = false}) {
  if (ts <= 0) return 'Jamais';
  final tsMs = isMillis ? ts : ts * 1000;
  final nowMs = DateTime.now().millisecondsSinceEpoch;
  final diffSec = ((nowMs - tsMs) / 1000).round().clamp(0, 1 << 30);
  if (diffSec < 45) return 'À l\'instant';
  if (diffSec < 3600) return 'Il y a ${(diffSec / 60).round()} min';
  if (diffSec < 86400) return 'Il y a ${(diffSec / 3600).round()} h';
  if (diffSec < 86400 * 7) return 'Il y a ${(diffSec / 86400).round()} j';
  final dt = DateTime.fromMillisecondsSinceEpoch(tsMs);
  final d = dt.day.toString().padLeft(2, '0');
  final m = dt.month.toString().padLeft(2, '0');
  final h = dt.hour.toString().padLeft(2, '0');
  final min = dt.minute.toString().padLeft(2, '0');
  return '$d/$m/${dt.year} $h:$min';
}

Color watchtowerSeverityColor(String severity) {
  switch (severity) {
    case 'critical':
      return const Color(0xFFE11D48);
    case 'warning':
      return const Color(0xFFEA580C);
    default:
      return const Color(0xFFD97706);
  }
}

IconData watchtowerSeverityIcon(String severity) {
  switch (severity) {
    case 'critical':
      return Icons.error_rounded;
    case 'warning':
      return Icons.warning_amber_rounded;
    default:
      return Icons.shield_outlined;
  }
}

String watchtowerSeverityTooltip(String severity) {
  switch (severity) {
    case 'critical':
      return 'Alerte sécurité critique';
    case 'warning':
      return 'Alerte sécurité recommandée';
    default:
      return 'Conseil sécurité (2FA disponible)';
  }
}

/// Subtle severity pill shown next to affected items in the list.
class WatchtowerSeverityBadge extends StatelessWidget {
  final String? severity;

  const WatchtowerSeverityBadge({super.key, required this.severity});

  @override
  Widget build(BuildContext context) {
    final sev = severity;
    if (sev == null || sev.isEmpty) return const SizedBox.shrink();
    final color = watchtowerSeverityColor(sev);
    return Tooltip(
      message: watchtowerSeverityTooltip(sev),
      child: Container(
        margin: const EdgeInsets.only(right: 6),
        width: 22,
        height: 22,
        decoration: BoxDecoration(
          color: color.withValues(alpha: 0.14),
          shape: BoxShape.circle,
        ),
        child: Icon(
          watchtowerSeverityIcon(sev),
          size: 13.5,
          color: color,
        ),
      ),
    );
  }
}

/// Compact security reminder banner displayed at the top of an item detail screen.
class ItemSecurityBanner extends StatelessWidget {
  final List<MobileSecurityAlert> alerts;
  final VoidCallback onEditItem;
  final Future<void> Function(String alertKey) onDismiss;
  final void Function(String message) onFeedback;

  const ItemSecurityBanner({
    super.key,
    required this.alerts,
    required this.onEditItem,
    required this.onDismiss,
    required this.onFeedback,
  });

  @override
  Widget build(BuildContext context) {
    if (alerts.isEmpty) return const SizedBox.shrink();
    final scheme = Theme.of(context).colorScheme;
    final top = alerts.first;
    final color = watchtowerSeverityColor(top.severity);
    final remaining = alerts.length - 1;

    final String headline;
    switch (top.kind) {
      case 'breached_password':
        headline = 'Mot de passe compromis dans une fuite';
      case 'weak_password':
        headline = 'Mot de passe faible';
      case 'reused_password':
        headline = 'Mot de passe réutilisé';
      case 'insecure_http':
        headline = 'Adresse non chiffrée (HTTP)';
      case 'two_fa_available':
        headline = 'Double authentification disponible';
      default:
        headline = 'Conseil de sécurité';
    }

    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: color.withValues(alpha: 0.08),
        borderRadius: BorderRadius.circular(14),
        border: Border.all(color: color.withValues(alpha: 0.34)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                width: 28,
                height: 28,
                decoration: BoxDecoration(
                  color: color.withValues(alpha: 0.16),
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Icon(watchtowerSeverityIcon(top.severity), size: 17, color: color),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      headline,
                      style: const TextStyle(fontWeight: FontWeight.w700, fontSize: 13.5),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      top.detail,
                      style: TextStyle(fontSize: 12.5, color: scheme.onSurfaceVariant, height: 1.35),
                    ),
                    if (remaining > 0) ...[
                      const SizedBox(height: 4),
                      Text(
                        '+ $remaining autre${remaining > 1 ? 's' : ''} alerte${remaining > 1 ? 's' : ''} sur cet élément',
                        style: TextStyle(
                          fontSize: 11.5,
                          fontWeight: FontWeight.w600,
                          color: color,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 10),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            children: [
              if (top.kind == 'two_fa_available' &&
                  top.actionUrl != null &&
                  top.actionUrl!.isNotEmpty)
                FilledButton.tonalIcon(
                  style: FilledButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                  ),
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: top.actionUrl!));
                    onFeedback('Lien du guide 2FA copié dans le presse-papiers.');
                  },
                  icon: const Icon(Icons.link_rounded, size: 15),
                  label: const Text('Copier lien 2FA', style: TextStyle(fontSize: 12)),
                ),
              OutlinedButton.icon(
                style: OutlinedButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 6),
                ),
                onPressed: onEditItem,
                icon: const Icon(Icons.edit_outlined, size: 15),
                label: Text(
                  top.kind == 'two_fa_available' ? 'Ajouter 2FA' : 'Corriger',
                  style: const TextStyle(fontSize: 12),
                ),
              ),
              TextButton(
                style: TextButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
                ),
                onPressed: () => onDismiss(top.key),
                child: const Text('Ignorer', style: TextStyle(fontSize: 12)),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

/// Modal bottom sheet for the Notification Bell: Security Alerts + Encrypted Activity Log.
class WatchtowerSheet extends StatefulWidget {
  final bool openJournal;
  final MobileSecurityAudit? initialAudit;
  final bool hibpEnabled;
  final Future<void> Function(bool enabled) onSetHibpEnabled;
  final Future<void> Function() onAuditMutated;
  final void Function(String itemId) onOpenItem;
  final VoidCallback onOpenSecurityTab;
  final void Function(String message) onFeedback;

  const WatchtowerSheet({
    super.key,
    this.openJournal = false,
    required this.initialAudit,
    required this.hibpEnabled,
    required this.onSetHibpEnabled,
    required this.onAuditMutated,
    required this.onOpenItem,
    required this.onOpenSecurityTab,
    required this.onFeedback,
  });

  @override
  State<WatchtowerSheet> createState() => _WatchtowerSheetState();
}

class _WatchtowerSheetState extends State<WatchtowerSheet> {
  int _tab = 0; // 0: Alertes, 1: Journal
  String _filter = 'all';
  MobileSecurityAudit? _audit;
  late bool _hibpEnabled;
  bool _hibpBusy = false;
  List<MobileActivityEvent> _events = [];
  bool _eventsLoading = false;
  bool _eventsFailed = false;
  String? _logAccount;
  String? _logVault;
  String _logSource = 'All activity';
  int _request = 0;
  int? _retentionDays;
  static const _periods = {7: '7 days', 14: '14 days', 0: '6 months'};

  Future<void> _setRetention(int days) async {
    if (_retentionDays == days) return;
    try {
      await setActivityRetentionDays(days: days);
      if (mounted) await _loadEvents();
    } catch (_) {
      if (mounted) widget.onFeedback(activityText('Local activity unavailable.'));
    }
  }

  Future<void> _clearLog() async {
    final account = _logAccount;
    if (account == null) return;
    final name = _events.firstWhere((row) => row.accountId == account).accountName;
    final confirmed = await showDialog<bool>(
      context: context,
      builder: (context) => AlertDialog(
        title: Text(name),
        content: Text(activityText('Clear all local activity for this account?')),
        actions: [
          TextButton(onPressed: () => Navigator.pop(context, false), child: Text(activityText('Cancel'))),
          TextButton(onPressed: () => Navigator.pop(context, true), child: Text(activityText('Clear activity'))),
        ],
      ),
    );
    if (!mounted || confirmed != true || _logAccount != account) return;
    try {
      await clearActivityLog(accountId: account);
      if (!mounted) return;
      widget.onFeedback(activityText('Activity cleared'));
      await _loadEvents();
    } catch (_) {
      if (mounted) widget.onFeedback(activityText('Local activity unavailable.'));
    }
  }


  @override
  void initState() {
    super.initState();
    _audit = widget.initialAudit;
    if (widget.openJournal) {
      _tab = 1;
      _loadEvents();
    }
    _hibpEnabled = widget.hibpEnabled;
    _reloadAudit();
  }

  Future<void> _reloadAudit() async {
    try {
      final fresh = await securityAudit();
      if (mounted) setState(() => _audit = fresh);
    } catch (_) {}
  }

  Future<void> _loadEvents() async {
    final request = ++_request;
    setState(() {
      _eventsLoading = true;
      _eventsFailed = false;
      _events = [];
    });
    try {
      final days = await activityRetentionDays();
      final list = await listActivityLog(limit: 0xffffffff);
      if (mounted && request == _request) {
        setState(() {
          _retentionDays = days;
          _events = list;
          if (!list.any((e) => e.accountId == _logAccount)) _logAccount = null;
          if (!list.any((e) => e.accountId == _logAccount && e.vaultId == _logVault)) _logVault = null;
          _eventsLoading = false;
        });
      }
    } catch (_) {
      if (mounted && request == _request) {
        setState(() {
          _eventsLoading = false;
          _eventsFailed = true;
        });
      }
    }
  }

  Future<void> _runHibp() async {
    if (_hibpBusy) return;
    if (!_hibpEnabled) {
      final confirmed = await showDialog<bool>(
        context: context,
        builder: (ctx) => AlertDialog(
          title: const Text('Vérifier les fuites (HIBP) ?'),
          content: const Text(
            'LocalVault utilise le protocole anonyme k-anonymity de Have I Been Pwned : seuls les 5 premiers caractères d\'une empreinte SHA-1 locale sont envoyés. Aucun mot de passe, site ni e-mail ne quitte votre appareil.',
          ),
          actions: [
            TextButton(
              onPressed: () => Navigator.of(ctx).pop(false),
              child: const Text('Annuler'),
            ),
            FilledButton(
              onPressed: () => Navigator.of(ctx).pop(true),
              child: const Text('Activer et vérifier'),
            ),
          ],
        ),
      );
      if (confirmed != true) return;
      await widget.onSetHibpEnabled(true);
      if (mounted) setState(() => _hibpEnabled = true);
    }

    setState(() => _hibpBusy = true);
    try {
      final res = await checkBreachedPasswords();
      await _reloadAudit();
      await widget.onAuditMutated();
      if (res.breached > 0) {
        widget.onFeedback(
          '${res.breached} mot${res.breached > 1 ? 's' : ''} de passe compromis détecté${res.breached > 1 ? 's' : ''}.',
        );
      } else {
        widget.onFeedback(
          'Aucune fuite trouvée (${res.checked} mot${res.checked > 1 ? 's' : ''} de passe vérifiés).',
        );
      }
    } catch (err) {
      widget.onFeedback(err.toString());
    } finally {
      if (mounted) setState(() => _hibpBusy = false);
    }
  }

  List<MobileSecurityAlert> _filteredAlerts(List<MobileSecurityAlert> all) {
    return all.where((a) {
      switch (_filter) {
        case 'breached':
          return a.kind == 'breached_password';
        case 'two_fa':
          return a.kind == 'two_fa_available';
        case 'passwords':
          return a.kind == 'weak_password' ||
              a.kind == 'reused_password' ||
              a.kind == 'insecure_http';
        case 'account':
          return a.kind == 'account_no_totp' || a.kind == 'account_no_recovery_kit';
        default:
          return true;
      }
    }).toList();
  }

  IconData _eventIcon(String kind) {
    switch (kind) {
      case 'unlock_success':
        return Icons.lock_open_rounded;
      case 'unlock_failed':
        return Icons.gpp_bad_rounded;
      case 'recovery_created':
      case 'recovery_used':
        return Icons.key_rounded;
      case 'export':
        return Icons.file_download_outlined;
      case 'hibp_check':
        return Icons.privacy_tip_outlined;
      case 'tfa_refresh':
        return Icons.public_rounded;
      default:
        return Icons.history_rounded;
    }
  }

  Color _eventColor(String kind, ColorScheme scheme) {
    switch (kind) {
      case 'unlock_success':
        return Colors.green.shade700;
      case 'unlock_failed':
        return const Color(0xFFE11D48);
      case 'export':
      case 'recovery_used':
        return const Color(0xFFD97706);
      default:
        return scheme.primary;
    }
  }

  @override
  Widget build(BuildContext context) {
    final scheme = Theme.of(context).colorScheme;
    final audit = _audit;
    final score = audit?.score ?? 100;
    final scoreColor = score >= 80
        ? Colors.green.shade700
        : score >= 55
            ? const Color(0xFFD97706)
            : const Color(0xFFE11D48);
    final totalAlerts = audit?.totalAlerts ?? 0;

    return DraggableScrollableSheet(
      initialChildSize: 0.82,
      minChildSize: 0.5,
      maxChildSize: 0.94,
      expand: false,
      builder: (_, scrollCtrl) => Column(
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(18, 6, 12, 10),
            child: Row(
              children: [
                const Text(
                  'Centre de sécurité',
                  style: TextStyle(fontSize: 18, fontWeight: FontWeight.w700),
                ),
                const SizedBox(width: 8),
                Container(
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
                  decoration: BoxDecoration(
                    color: scoreColor.withValues(alpha: 0.14),
                    borderRadius: BorderRadius.circular(999),
                  ),
                  child: Text(
                    '$score/100',
                    style: TextStyle(
                      fontSize: 12,
                      fontWeight: FontWeight.w700,
                      color: scoreColor,
                    ),
                  ),
                ),
                const Spacer(),
                IconButton(
                  icon: const Icon(Icons.close_rounded),
                  onPressed: () => Navigator.of(context).pop(),
                ),
              ],
            ),
          ),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 16),
            child: SegmentedButton<int>(
              segments: [
                ButtonSegment(
                  value: 0,
                  label: Text(totalAlerts > 0 ? 'Alertes ($totalAlerts)' : 'Alertes'),
                  icon: const Icon(Icons.shield_outlined, size: 17),
                ),
                ButtonSegment(
                  value: 1,
                  label: Text(activityText('Journal')),
                  icon: const Icon(Icons.history_rounded, size: 17),
                ),
              ],
              selected: {_tab},
              onSelectionChanged: (sel) {
                final next = sel.first;
                setState(() => _tab = next);
                if (next == 1) _loadEvents();
              },
            ),
          ),
          const SizedBox(height: 10),
          Expanded(
            child: _tab == 0
                ? _buildAlertsTab(scrollCtrl, scheme, audit)
                : _buildJournalTab(scrollCtrl, scheme),
          ),
          Container(
            padding: const EdgeInsets.fromLTRB(16, 8, 16, 14),
            decoration: BoxDecoration(
              border: Border(top: BorderSide(color: scheme.outlineVariant.withValues(alpha: 0.5))),
            ),
            child: Row(
              children: [
                Expanded(
                  child: Text(
                    _tab == 0
                        ? '${audit?.tfaDomainCount ?? 1654} sites · 2FA Directory (MIT)'
                        : activityText('Encrypted on this device'),
                    style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
                if (_tab == 0 && (audit?.dismissedCount ?? 0) > 0)
                  TextButton(
                    onPressed: () async {
                      await restoreAllSecurityAlerts();
                      await _reloadAudit();
                      await widget.onAuditMutated();
                      widget.onFeedback('Alertes ignorées réaffichées.');
                    },
                    child: Text('Réafficher (${audit!.dismissedCount})'),
                  ),
                if (_tab == 1 && _logAccount != null && _events.isNotEmpty)
                  TextButton(onPressed: _clearLog, child: Text(activityText('Clear activity'))),
              ],
            ),
          ),
        ],
      ),
    );
  }

  Widget _buildAlertsTab(
    ScrollController scrollCtrl,
    ColorScheme scheme,
    MobileSecurityAudit? audit,
  ) {
    final allAlerts = audit?.alerts ?? const <MobileSecurityAlert>[];
    final filtered = _filteredAlerts(allAlerts);
    final lastHibp = audit?.hibpLastCheckedEpoch.toInt() ?? 0;

    return ListView(
      controller: scrollCtrl,
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
      children: [
        // Opt-in HIBP bar
        Container(
          padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 10),
          decoration: BoxDecoration(
            color: scheme.surfaceContainerHighest.withValues(alpha: 0.5),
            borderRadius: BorderRadius.circular(12),
          ),
          child: Row(
            children: [
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    const Text(
                      'Fuites de mots de passe (HIBP)',
                      style: TextStyle(fontWeight: FontWeight.w600, fontSize: 13),
                    ),
                    Text(
                      lastHibp > 0
                          ? 'Vérifié : ${formatRelativeFrench(lastHibp)}'
                          : 'Opt-in · k-anonymity SHA-1 local',
                      style: TextStyle(fontSize: 11.5, color: scheme.onSurfaceVariant),
                    ),
                  ],
                ),
              ),
              FilledButton.tonal(
                onPressed: _hibpBusy ? null : _runHibp,
                child: Text(_hibpBusy ? 'Vérif…' : 'Vérifier'),
              ),
            ],
          ),
        ),
        const SizedBox(height: 10),
        SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          child: Row(
            children: [
              _filterChip('Toutes (${allAlerts.length})', 'all'),
              if ((audit?.breachedCount ?? 0) > 0)
                _filterChip('Fuites (${audit!.breachedCount})', 'breached'),
              if ((audit?.twoFaAvailableCount ?? 0) > 0)
                _filterChip('2FA dispo (${audit!.twoFaAvailableCount})', 'two_fa'),
              if ((audit?.weakIds.length ?? 0) +
                      (audit?.reusedIds.length ?? 0) +
                      (audit?.insecureHttpCount ?? 0) >
                  0)
                _filterChip('Mots de passe', 'passwords'),
              if ((audit?.accountAlertCount ?? 0) > 0)
                _filterChip('Compte (${audit!.accountAlertCount})', 'account'),
            ],
          ),
        ),
        const SizedBox(height: 10),
        if (filtered.isEmpty)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 32),
            child: Column(
              children: [
                Icon(Icons.verified_user_rounded, size: 36, color: Colors.green.shade600),
                const SizedBox(height: 8),
                const Text(
                  'Tout est au vert',
                  style: TextStyle(fontWeight: FontWeight.w700, fontSize: 15),
                ),
                const SizedBox(height: 4),
                Text(
                  'Aucune alerte active pour ce filtre.',
                  style: TextStyle(fontSize: 13, color: scheme.onSurfaceVariant),
                ),
              ],
            ),
          )
        else
          for (final alert in filtered) ...[
            _buildAlertCard(alert, scheme),
            const SizedBox(height: 8),
          ],
      ],
    );
  }

  Widget _filterChip(String label, String value) {
    return Padding(
      padding: const EdgeInsets.only(right: 6),
      child: FilterChip(
        label: Text(label, style: const TextStyle(fontSize: 12)),
        selected: _filter == value,
        onSelected: (_) => setState(() => _filter = value),
      ),
    );
  }

  Widget _buildAlertCard(MobileSecurityAlert alert, ColorScheme scheme) {
    final color = watchtowerSeverityColor(alert.severity);
    return Container(
      padding: const EdgeInsets.all(12),
      decoration: BoxDecoration(
        color: scheme.surfaceContainerHighest.withValues(alpha: 0.35),
        borderRadius: BorderRadius.circular(12),
        border: Border(left: BorderSide(color: color, width: 3.5)),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Icon(watchtowerSeverityIcon(alert.severity), size: 18, color: color),
              const SizedBox(width: 8),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(
                      alert.title,
                      style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13.5),
                    ),
                    const SizedBox(height: 2),
                    Text(
                      alert.detail,
                      style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant, height: 1.35),
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            runSpacing: 6,
            children: [
              if (alert.itemId != null && alert.itemId!.isNotEmpty)
                OutlinedButton(
                  style: OutlinedButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                  ),
                  onPressed: () {
                    Navigator.of(context).pop();
                    widget.onOpenItem(alert.itemId!);
                  },
                  child: const Text('Ouvrir', style: TextStyle(fontSize: 12)),
                )
              else
                OutlinedButton(
                  style: OutlinedButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 4),
                  ),
                  onPressed: () {
                    Navigator.of(context).pop();
                    widget.onOpenSecurityTab();
                  },
                  child: const Text('Configurer', style: TextStyle(fontSize: 12)),
                ),
              if (alert.actionUrl != null && alert.actionUrl!.isNotEmpty)
                TextButton.icon(
                  style: TextButton.styleFrom(
                    visualDensity: VisualDensity.compact,
                    padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                  ),
                  onPressed: () async {
                    await Clipboard.setData(ClipboardData(text: alert.actionUrl!));
                    widget.onFeedback('Lien du guide 2FA copié.');
                  },
                  icon: const Icon(Icons.link_rounded, size: 14),
                  label: const Text('Guide 2FA', style: TextStyle(fontSize: 12)),
                ),
              TextButton(
                style: TextButton.styleFrom(
                  visualDensity: VisualDensity.compact,
                  padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 4),
                ),
                onPressed: () async {
                  await dismissSecurityAlert(alertKey: alert.key);
                  await _reloadAudit();
                  await widget.onAuditMutated();
                  widget.onFeedback('Alerte ignorée.');
                },
                child: const Text('Ignorer', style: TextStyle(fontSize: 12)),
              ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _buildJournalTab(ScrollController scrollCtrl, ColorScheme scheme) {
    if (_eventsLoading) {
      return const Center(child: CircularProgressIndicator());
    }
    String stamp(MobileActivityEvent event) {
      final date = DateTime.fromMillisecondsSinceEpoch(event.tsMs.toInt());
      final parts = date.toString().split('.').first.split(' ');
      final day = WidgetsBinding.instance.platformDispatcher.locale.languageCode == 'en'
          ? parts.first : parts.first.split('-').reversed.join('/');
      return '$day · ${parts.last}';
    }
    final accounts = {for (final row in _events) row.accountId: row.accountName};
    final scoped = _events.where((row) => _logAccount == null || row.accountId == _logAccount);
    final vaults = {for (final row in scoped) if (row.vaultId != null) row.vaultId!: row.vaultName};
    final unlock = scoped.where((row) => ['unlock', 'unlock_success'].contains(row.kind)).firstOrNull;
    final rows = scoped.where((row) =>
        (_logVault == null || row.vaultId == _logVault) &&
        (_logSource == 'All activity' || activitySource(row.kind) == _logSource ||
            (_logSource == 'AI agents' && row.kind == 'agent_alert'))).toList();
    Widget filter(String label, bool selected, VoidCallback select) => ChoiceChip(
      label: Text(label, overflow: TextOverflow.ellipsis),
      selected: selected,
      onSelected: (_) => setState(select),
    );
    Widget filters() => Wrap(spacing: 6, runSpacing: 4, children: [
      SizedBox(width: double.infinity, child: Wrap(spacing: 6, crossAxisAlignment: WrapCrossAlignment.center, children: [
        Text(activityText('Delete local activity after')),
        for (final period in _periods.entries)
          ChoiceChip(label: Text(activityText(period.value)), selected: _retentionDays == period.key,
            onSelected: (_) => _setRetention(period.key)),
      ])),
      IconButton(tooltip: activityText('Refresh'), onPressed: _loadEvents, icon: const Icon(Icons.refresh)),
      filter(activityText('All accounts'), _logAccount == null, () { _logAccount = null; _logVault = null; }),
      for (final entry in accounts.entries)
        filter(entry.value, entry.key == _logAccount, () { _logAccount = entry.key; _logVault = null; }),
      if (_logAccount != null) ...[
        filter(activityText('All vaults'), _logVault == null, () => _logVault = null),
        for (final entry in vaults.entries)
          filter(entry.value, entry.key == _logVault, () => _logVault = entry.key),
      ],
      for (final key in ['All activity', 'App', 'AI agents', 'Browser', 'Alerts'])
        filter(activityText(key), _logSource == key, () => _logSource = key),
      if (unlock != null)
        Text([activityText('Last unlock on this device'), unlock.accountName, stamp(unlock)].join(' · ')),
      if (rows.isEmpty) Text(activityText(_eventsFailed ? 'Local activity unavailable.' : 'No activity')),
    ]);
    return ListView.separated(
      controller: scrollCtrl,
      padding: const EdgeInsets.fromLTRB(16, 0, 16, 16),
      itemCount: rows.length + 1,
      separatorBuilder: (_, _) => const SizedBox(height: 8),
      itemBuilder: (_, idx) {
        if (idx == 0) return filters();
        final ev = rows[idx - 1];
        final color = _eventColor(ev.kind, scheme);
        return Container(
          padding: const EdgeInsets.all(11),
          decoration: BoxDecoration(
            color: scheme.surfaceContainerHighest.withValues(alpha: 0.35),
            borderRadius: BorderRadius.circular(11),
          ),
          child: Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Container(
                width: 28,
                height: 28,
                decoration: BoxDecoration(
                  color: color.withValues(alpha: 0.14),
                  borderRadius: BorderRadius.circular(8),
                ),
                child: Icon(_eventIcon(ev.kind), size: 16, color: color),
              ),
              const SizedBox(width: 10),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(activityName(ev.kind, ev.detail),
                        style: const TextStyle(fontWeight: FontWeight.w600, fontSize: 13)),
                    const SizedBox(height: 2),
                    Text([ev.accountName, if (ev.vaultName.isNotEmpty) ev.vaultName,
                      if (ev.itemId != null) ev.title].join(' · '),
                      style: TextStyle(fontSize: 12, color: scheme.onSurfaceVariant)),
                    Text(stamp(ev), style: TextStyle(fontSize: 11, color: scheme.onSurfaceVariant)),
                  ],
                ),
              ),
            ],
          ),
        );
      },
    );
  }
}

import 'package:flutter/widgets.dart';

import '../platform/platform_services.dart';
import '../state/app_controller.dart';
import '../theme/theme.dart';

/// Hands the controller and platform services to the widget tree and
/// rebuilds dependents when the controller changes.
class AppScope extends InheritedNotifier<AppController> {
  const AppScope({
    super.key,
    required AppController controller,
    required this.platform,
    required super.child,
  }) : super(notifier: controller);

  final PlatformServices platform;

  static AppScope _of(BuildContext context) {
    final scope = context.dependOnInheritedWidgetOfExactType<AppScope>();
    assert(scope != null, 'No AppScope above this widget');
    return scope!;
  }

  /// The controller; the caller rebuilds when it notifies.
  static AppController of(BuildContext context) => _of(context).notifier!;

  /// The controller, without subscribing. For callbacks.
  static AppController read(BuildContext context) =>
      context.getInheritedWidgetOfExactType<AppScope>()!.notifier!;

  static PlatformServices platformOf(BuildContext context) =>
      context.getInheritedWidgetOfExactType<AppScope>()!.platform;
}

extension LayoutContext on BuildContext {
  /// Desktop-style layout: side rail and a two-column timeline.
  bool get isWide =>
      MediaQuery.sizeOf(this).width >= FbShape.wideBreakpoint;
}

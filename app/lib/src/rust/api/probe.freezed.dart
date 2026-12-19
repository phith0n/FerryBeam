// GENERATED CODE - DO NOT MODIFY BY HAND
// coverage:ignore-file
// ignore_for_file: type=lint, type=warning, deprecated_member_use, deprecated_member_use_from_same_package
// ignore_for_file: unused_element, deprecated_member_use, deprecated_member_use_from_same_package, use_function_type_syntax_for_parameters, unnecessary_const, avoid_init_to_null, invalid_override_different_default_values_named, prefer_expression_function_bodies, annotate_overrides, invalid_annotation_target, unnecessary_question_mark

part of 'probe.dart';

// **************************************************************************
// FreezedGenerator
// **************************************************************************

// GENERATED CODE - DO NOT MODIFY BY HAND
// dart format off
T _$identity<T>(T value) => value;
/// @nodoc
mixin _$ProbeEvent {





@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ProbeEvent);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'ProbeEvent()';
}


}

/// @nodoc
class $ProbeEventCopyWith<$Res>  {
$ProbeEventCopyWith(ProbeEvent _, $Res Function(ProbeEvent) __);
}


/// Adds pattern-matching-related methods to [ProbeEvent].
extension ProbeEventPatterns on ProbeEvent {
/// A variant of `map` that fallback to returning `orElse`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeMap<TResult extends Object?>({TResult Function( ProbeEvent_Tick value)?  tick,TResult Function( ProbeEvent_Relay value)?  relay,TResult Function( ProbeEvent_DirectAddrs value)?  directAddrs,TResult Function( ProbeEvent_Done value)?  done,required TResult orElse(),}){
final _that = this;
switch (_that) {
case ProbeEvent_Tick() when tick != null:
return tick(_that);case ProbeEvent_Relay() when relay != null:
return relay(_that);case ProbeEvent_DirectAddrs() when directAddrs != null:
return directAddrs(_that);case ProbeEvent_Done() when done != null:
return done(_that);case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// Callbacks receives the raw object, upcasted.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case final Subclass2 value:
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult map<TResult extends Object?>({required TResult Function( ProbeEvent_Tick value)  tick,required TResult Function( ProbeEvent_Relay value)  relay,required TResult Function( ProbeEvent_DirectAddrs value)  directAddrs,required TResult Function( ProbeEvent_Done value)  done,}){
final _that = this;
switch (_that) {
case ProbeEvent_Tick():
return tick(_that);case ProbeEvent_Relay():
return relay(_that);case ProbeEvent_DirectAddrs():
return directAddrs(_that);case ProbeEvent_Done():
return done(_that);}
}
/// A variant of `map` that fallback to returning `null`.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case final Subclass value:
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? mapOrNull<TResult extends Object?>({TResult? Function( ProbeEvent_Tick value)?  tick,TResult? Function( ProbeEvent_Relay value)?  relay,TResult? Function( ProbeEvent_DirectAddrs value)?  directAddrs,TResult? Function( ProbeEvent_Done value)?  done,}){
final _that = this;
switch (_that) {
case ProbeEvent_Tick() when tick != null:
return tick(_that);case ProbeEvent_Relay() when relay != null:
return relay(_that);case ProbeEvent_DirectAddrs() when directAddrs != null:
return directAddrs(_that);case ProbeEvent_Done() when done != null:
return done(_that);case _:
  return null;

}
}
/// A variant of `when` that fallback to an `orElse` callback.
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return orElse();
/// }
/// ```

@optionalTypeArgs TResult maybeWhen<TResult extends Object?>({TResult Function( int seq,  BigInt uptimeMs)?  tick,TResult Function( String? url,  bool connected)?  relay,TResult Function( List<String> addrs)?  directAddrs,TResult Function()?  done,required TResult orElse(),}) {final _that = this;
switch (_that) {
case ProbeEvent_Tick() when tick != null:
return tick(_that.seq,_that.uptimeMs);case ProbeEvent_Relay() when relay != null:
return relay(_that.url,_that.connected);case ProbeEvent_DirectAddrs() when directAddrs != null:
return directAddrs(_that.addrs);case ProbeEvent_Done() when done != null:
return done();case _:
  return orElse();

}
}
/// A `switch`-like method, using callbacks.
///
/// As opposed to `map`, this offers destructuring.
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case Subclass2(:final field2):
///     return ...;
/// }
/// ```

@optionalTypeArgs TResult when<TResult extends Object?>({required TResult Function( int seq,  BigInt uptimeMs)  tick,required TResult Function( String? url,  bool connected)  relay,required TResult Function( List<String> addrs)  directAddrs,required TResult Function()  done,}) {final _that = this;
switch (_that) {
case ProbeEvent_Tick():
return tick(_that.seq,_that.uptimeMs);case ProbeEvent_Relay():
return relay(_that.url,_that.connected);case ProbeEvent_DirectAddrs():
return directAddrs(_that.addrs);case ProbeEvent_Done():
return done();}
}
/// A variant of `when` that fallback to returning `null`
///
/// It is equivalent to doing:
/// ```dart
/// switch (sealedClass) {
///   case Subclass(:final field):
///     return ...;
///   case _:
///     return null;
/// }
/// ```

@optionalTypeArgs TResult? whenOrNull<TResult extends Object?>({TResult? Function( int seq,  BigInt uptimeMs)?  tick,TResult? Function( String? url,  bool connected)?  relay,TResult? Function( List<String> addrs)?  directAddrs,TResult? Function()?  done,}) {final _that = this;
switch (_that) {
case ProbeEvent_Tick() when tick != null:
return tick(_that.seq,_that.uptimeMs);case ProbeEvent_Relay() when relay != null:
return relay(_that.url,_that.connected);case ProbeEvent_DirectAddrs() when directAddrs != null:
return directAddrs(_that.addrs);case ProbeEvent_Done() when done != null:
return done();case _:
  return null;

}
}

}

/// @nodoc


class ProbeEvent_Tick extends ProbeEvent {
  const ProbeEvent_Tick({required this.seq, required this.uptimeMs}): super._();
  

 final  int seq;
 final  BigInt uptimeMs;

/// Create a copy of ProbeEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ProbeEvent_TickCopyWith<ProbeEvent_Tick> get copyWith => _$ProbeEvent_TickCopyWithImpl<ProbeEvent_Tick>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ProbeEvent_Tick&&(identical(other.seq, seq) || other.seq == seq)&&(identical(other.uptimeMs, uptimeMs) || other.uptimeMs == uptimeMs));
}


@override
int get hashCode {
    return Object.hash(runtimeType,seq,uptimeMs);
}

@override
String toString() {
    return 'ProbeEvent.tick(seq: $seq, uptimeMs: $uptimeMs)';
}


}

/// @nodoc
abstract mixin class $ProbeEvent_TickCopyWith<$Res> implements $ProbeEventCopyWith<$Res> {
  factory $ProbeEvent_TickCopyWith(ProbeEvent_Tick value, $Res Function(ProbeEvent_Tick) _then) = _$ProbeEvent_TickCopyWithImpl;
@useResult
$Res call({
 int seq, BigInt uptimeMs
});




}
/// @nodoc
class _$ProbeEvent_TickCopyWithImpl<$Res>
    implements $ProbeEvent_TickCopyWith<$Res> {
  _$ProbeEvent_TickCopyWithImpl(this._self, this._then);

  final ProbeEvent_Tick _self;
  final $Res Function(ProbeEvent_Tick) _then;

/// Create a copy of ProbeEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? seq = null,Object? uptimeMs = null,}) {
  return _then(ProbeEvent_Tick(
seq: null == seq ? _self.seq : seq // ignore: cast_nullable_to_non_nullable
as int,uptimeMs: null == uptimeMs ? _self.uptimeMs : uptimeMs // ignore: cast_nullable_to_non_nullable
as BigInt,
  ));
}


}

/// @nodoc


class ProbeEvent_Relay extends ProbeEvent {
  const ProbeEvent_Relay({this.url, required this.connected}): super._();
  

 final  String? url;
 final  bool connected;

/// Create a copy of ProbeEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ProbeEvent_RelayCopyWith<ProbeEvent_Relay> get copyWith => _$ProbeEvent_RelayCopyWithImpl<ProbeEvent_Relay>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ProbeEvent_Relay&&(identical(other.url, url) || other.url == url)&&(identical(other.connected, connected) || other.connected == connected));
}


@override
int get hashCode {
    return Object.hash(runtimeType,url,connected);
}

@override
String toString() {
    return 'ProbeEvent.relay(url: $url, connected: $connected)';
}


}

/// @nodoc
abstract mixin class $ProbeEvent_RelayCopyWith<$Res> implements $ProbeEventCopyWith<$Res> {
  factory $ProbeEvent_RelayCopyWith(ProbeEvent_Relay value, $Res Function(ProbeEvent_Relay) _then) = _$ProbeEvent_RelayCopyWithImpl;
@useResult
$Res call({
 String? url, bool connected
});




}
/// @nodoc
class _$ProbeEvent_RelayCopyWithImpl<$Res>
    implements $ProbeEvent_RelayCopyWith<$Res> {
  _$ProbeEvent_RelayCopyWithImpl(this._self, this._then);

  final ProbeEvent_Relay _self;
  final $Res Function(ProbeEvent_Relay) _then;

/// Create a copy of ProbeEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? url = freezed,Object? connected = null,}) {
  return _then(ProbeEvent_Relay(
url: freezed == url ? _self.url : url // ignore: cast_nullable_to_non_nullable
as String?,connected: null == connected ? _self.connected : connected // ignore: cast_nullable_to_non_nullable
as bool,
  ));
}


}

/// @nodoc


class ProbeEvent_DirectAddrs extends ProbeEvent {
  const ProbeEvent_DirectAddrs({required  List<String> addrs}): _addrs = addrs,super._();
  

 final  List<String> _addrs;
 List<String> get addrs {
  if (_addrs is EqualUnmodifiableListView) return _addrs;
  // ignore: implicit_dynamic_type
  return EqualUnmodifiableListView(_addrs);
}


/// Create a copy of ProbeEvent
/// with the given fields replaced by the non-null parameter values.
@JsonKey(includeFromJson: false, includeToJson: false)
@pragma('vm:prefer-inline')
$ProbeEvent_DirectAddrsCopyWith<ProbeEvent_DirectAddrs> get copyWith => _$ProbeEvent_DirectAddrsCopyWithImpl<ProbeEvent_DirectAddrs>(this, _$identity);



@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ProbeEvent_DirectAddrs&&const DeepCollectionEquality().equals(other.addrs, _addrs));
}


@override
int get hashCode {
    return Object.hash(runtimeType,const DeepCollectionEquality().hash(_addrs));
}

@override
String toString() {
    return 'ProbeEvent.directAddrs(addrs: $addrs)';
}


}

/// @nodoc
abstract mixin class $ProbeEvent_DirectAddrsCopyWith<$Res> implements $ProbeEventCopyWith<$Res> {
  factory $ProbeEvent_DirectAddrsCopyWith(ProbeEvent_DirectAddrs value, $Res Function(ProbeEvent_DirectAddrs) _then) = _$ProbeEvent_DirectAddrsCopyWithImpl;
@useResult
$Res call({
 List<String> addrs
});




}
/// @nodoc
class _$ProbeEvent_DirectAddrsCopyWithImpl<$Res>
    implements $ProbeEvent_DirectAddrsCopyWith<$Res> {
  _$ProbeEvent_DirectAddrsCopyWithImpl(this._self, this._then);

  final ProbeEvent_DirectAddrs _self;
  final $Res Function(ProbeEvent_DirectAddrs) _then;

/// Create a copy of ProbeEvent
/// with the given fields replaced by the non-null parameter values.
@pragma('vm:prefer-inline') $Res call({Object? addrs = null,}) {
  return _then(ProbeEvent_DirectAddrs(
addrs: null == addrs ? _self._addrs : addrs // ignore: cast_nullable_to_non_nullable
as List<String>,
  ));
}


}

/// @nodoc


class ProbeEvent_Done extends ProbeEvent {
  const ProbeEvent_Done(): super._();
  






@override
bool operator ==(Object other) {
    return identical(this, other) || (other.runtimeType == runtimeType&&other is ProbeEvent_Done);
}


@override
int get hashCode => runtimeType.hashCode;

@override
String toString() {
    return 'ProbeEvent.done()';
}


}




// dart format on

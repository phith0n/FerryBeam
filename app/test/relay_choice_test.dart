import 'package:ferrybeam/backend/relay_choice.dart';
import 'package:flutter_test/flutter_test.dart';

void main() {
  test('addresses compare the way a person would', () {
    expect(
      normalizeRelayUrl('HTTPS://Relay.Example.com./'),
      'https://relay.example.com',
    );
    expect(
      normalizeRelayUrl(' https://relay.example.com:8443/x '),
      'https://relay.example.com:8443/x',
    );
  });

  test('address validation', () {
    expect(validateRelayUrl(''), RelayUrlProblem.empty);
    expect(
      validateRelayUrl('http://relay.example.com'),
      RelayUrlProblem.notHttps,
    );
    expect(validateRelayUrl('relay.example.com'), RelayUrlProblem.notHttps);
    expect(validateRelayUrl('https://'), RelayUrlProblem.invalid);
    expect(validateRelayUrl('https://localhost'), RelayUrlProblem.invalid);
    expect(validateRelayUrl('https://a b.com'), RelayUrlProblem.invalid);
    expect(
      validateRelayUrl('https://relay.example.com/?x=1'),
      RelayUrlProblem.hasQuery,
    );
    expect(validateRelayUrl('https://relay.example.com'), isNull);
    expect(validateRelayUrl(' https://relay.example.com:8443/ '), isNull);
  });
}

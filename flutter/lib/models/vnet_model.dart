import 'dart:async';
import 'dart:convert';

import 'package:flutter/foundation.dart';
import 'package:get/get.dart';

import 'platform_model.dart';

class VnetPeer {
  final int peerId;
  final String hostname;
  final String ipv4;
  final double latencyMs;
  final bool isP2p;
  final String tunnelProto;
  final double lossRate;
  final String version;

  const VnetPeer({
    required this.peerId,
    required this.hostname,
    required this.ipv4,
    required this.latencyMs,
    required this.isP2p,
    required this.tunnelProto,
    required this.lossRate,
    required this.version,
  });

  factory VnetPeer.fromJson(Map<String, dynamic> json) {
    return VnetPeer(
      peerId: (json['peer_id'] as num?)?.toInt() ?? 0,
      hostname: (json['hostname'] as String?) ?? '',
      ipv4: (json['ipv4'] as String?) ?? '',
      latencyMs: (json['latency_ms'] as num?)?.toDouble() ?? 0.0,
      isP2p: (json['is_p2p'] as bool?) ?? false,
      tunnelProto: (json['tunnel_proto'] as String?) ?? '',
      lossRate: (json['loss_rate'] as num?)?.toDouble() ?? 0.0,
      version: (json['version'] as String?) ?? '',
    );
  }
}

class VnetStatus {
  final bool enabled;
  final bool configured;
  final bool running;
  final String myIpv4;
  final String hostname;
  final String natType;
  final String? socks5Addr;
  final int directPort;
  final int peersCount;
  final String? error;

  const VnetStatus({
    this.enabled = true,
    this.configured = false,
    this.running = false,
    this.myIpv4 = '',
    this.hostname = '',
    this.natType = 'Unknown',
    this.socks5Addr,
    this.directPort = 21128,
    this.peersCount = 0,
    this.error,
  });

  factory VnetStatus.fromJson(Map<String, dynamic> json) {
    return VnetStatus(
      enabled: (json['enabled'] as bool?) ?? true,
      configured: (json['configured'] as bool?) ?? false,
      running: (json['running'] as bool?) ?? false,
      myIpv4: (json['my_ipv4'] as String?) ?? '',
      hostname: (json['hostname'] as String?) ?? '',
      natType: (json['nat_type'] as String?) ?? 'Unknown',
      socks5Addr: json['socks5_addr'] as String?,
      directPort: (json['direct_port'] as num?)?.toInt() ?? 21128,
      peersCount: (json['peers_count'] as num?)?.toInt() ?? 0,
      error: json['error'] as String?,
    );
  }
}

class VnetConfig {
  bool enabled;
  String networkName;
  String networkSecret;
  String ipv4;
  String hostname;
  String nodeMode; // 'public' | 'custom' | 'both'
  List<String> publicPeers;
  List<String> customPeers;
  int directPort;
  bool enableIdMode;

  VnetConfig({
    this.enabled = true,
    this.networkName = '',
    this.networkSecret = '',
    this.ipv4 = '',
    this.hostname = '',
    this.nodeMode = 'public',
    List<String>? publicPeers,
    List<String>? customPeers,
    this.directPort = 21128,
    this.enableIdMode = false,
  })  : publicPeers = publicPeers ?? <String>[],
        customPeers = customPeers ?? <String>[];

  factory VnetConfig.fromJson(Map<String, dynamic> json) {
    return VnetConfig(
      enabled: (json['enabled'] as bool?) ?? true,
      networkName: (json['network_name'] as String?) ?? '',
      networkSecret: (json['network_secret'] as String?) ?? '',
      ipv4: (json['ipv4'] as String?) ?? '',
      hostname: (json['hostname'] as String?) ?? '',
      nodeMode: (json['node_mode'] as String?) ?? 'public',
      publicPeers: ((json['public_peers'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      customPeers: ((json['custom_peers'] as List?) ?? const [])
          .map((e) => e.toString())
          .toList(),
      directPort: (json['direct_port'] as num?)?.toInt() ?? 21128,
      enableIdMode: (json['enable_id_mode'] as bool?) ?? false,
    );
  }

  Map<String, dynamic> toJson() => {
        'enabled': enabled,
        'network_name': networkName.trim(),
        'network_secret': networkSecret.trim(),
        'ipv4': ipv4.trim(),
        'hostname': hostname.trim(),
        'node_mode': nodeMode,
        'public_peers': publicPeers
            .map((e) => e.trim())
            .where((e) => e.isNotEmpty)
            .toList(),
        'custom_peers': customPeers
            .map((e) => e.trim())
            .where((e) => e.isNotEmpty)
            .toList(),
        'direct_port': directPort,
        'enable_id_mode': enableIdMode,
      };
}

class VnetController extends GetxController {
  static VnetController get to {
    if (!Get.isRegistered<VnetController>()) {
      Get.put<VnetController>(VnetController(), permanent: true);
    }
    return Get.find<VnetController>();
  }

  final Rx<VnetStatus> status = const VnetStatus().obs;
  final RxList<VnetPeer> peers = <VnetPeer>[].obs;
  final Rx<VnetConfig> config = VnetConfig().obs;
  final RxBool loading = false.obs;
  final RxBool wizardPrompted = false.obs;

  Timer? _pollTimer;

  @override
  void onInit() {
    super.onInit();
    refreshAll();
    _pollTimer = Timer.periodic(const Duration(seconds: 2), (_) {
      refreshLive();
    });
  }

  @override
  void onClose() {
    _pollTimer?.cancel();
    super.onClose();
  }

  Future<void> refreshAll() async {
    await loadConfig();
    await refreshLive();
  }

  Future<void> loadConfig() async {
    try {
      final raw = await bind.mainGetVnetConfig();
      if (raw.isNotEmpty) {
        final decoded = jsonDecode(raw) as Map<String, dynamic>;
        config.value = VnetConfig.fromJson(decoded);
      }
    } catch (e) {
      debugPrint('Failed to load vnet config: $e');
    }
  }

  Future<void> refreshLive() async {
    try {
      final statusRaw = await bind.mainGetVnetStatus();
      if (statusRaw.isNotEmpty) {
        final decoded = jsonDecode(statusRaw) as Map<String, dynamic>;
        status.value = VnetStatus.fromJson(decoded);
      }
      final peersRaw = await bind.mainGetVnetPeers();
      if (peersRaw.isNotEmpty) {
        final list = jsonDecode(peersRaw) as List<dynamic>;
        peers.assignAll(
          list
              .whereType<Map<String, dynamic>>()
              .map(VnetPeer.fromJson)
              .toList(),
        );
      }
    } catch (e) {
      debugPrint('Failed to refresh vnet live status: $e');
    }
  }

  Future<String?> saveConfig(VnetConfig newConfig) async {
    loading.value = true;
    try {
      await bind.mainSetVnetConfig(json: jsonEncode(newConfig.toJson()));
      config.value = newConfig;
      await refreshLive();
      return null;
    } catch (e) {
      return e.toString();
    } finally {
      loading.value = false;
    }
  }

  Future<String?> restart() async {
    loading.value = true;
    try {
      await bind.mainRestartVnet();
      await refreshLive();
      return null;
    } catch (e) {
      return e.toString();
    } finally {
      loading.value = false;
    }
  }

  static bool isValidVirtualIpv4(String input) {
    final s = input.trim();
    if (s.isEmpty) return false;
    final parts = s.split('/');
    if (parts.length > 2) return false;
    final ipParts = parts[0].split('.');
    if (ipParts.length != 4) return false;
    final octets = <int>[];
    for (final p in ipParts) {
      final v = int.tryParse(p);
      if (v == null || v < 0 || v > 255) return false;
      octets.add(v);
    }
    if (octets[0] == 0 || octets[0] == 127) return false;
    if (parts.length == 2) {
      final prefix = int.tryParse(parts[1]);
      if (prefix == null || prefix < 1 || prefix > 32) return false;
    }
    return true;
  }

  static List<String> parsePeersInput(String raw) {
    return raw
        .split(RegExp(r'[\n,;]+'))
        .map((e) => e.trim())
        .where((e) => e.isNotEmpty)
        .toList();
  }
}

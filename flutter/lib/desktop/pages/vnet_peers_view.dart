import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../models/vnet_model.dart';
import 'desktop_setting_page.dart';
import 'vnet_setup_wizard.dart';

/// Main "My Network" device list for Zdesk: lists every online device in the
/// embedded EasyTier mesh and connects directly over the encrypted mesh on click.
class VnetPeersView extends StatelessWidget {
  const VnetPeersView({Key? key}) : super(key: key);

  @override
  Widget build(BuildContext context) {
    final controller = VnetController.to;
    final theme = Theme.of(context);

    return Obx(() {
      final status = controller.status.value;
      final peers = controller.peers;

      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          _buildStatusBanner(context, controller, status, theme),
          const SizedBox(height: 10),
          Expanded(
            child: !status.configured
                ? _buildUnconfiguredState(context, theme)
                : peers.isEmpty
                    ? _buildEmptyPeersState(context, status, controller, theme)
                    : ListView.separated(
                        padding: const EdgeInsets.only(right: 12, bottom: 12),
                        itemCount: peers.length,
                        separatorBuilder: (_, __) => const SizedBox(height: 8),
                        itemBuilder: (context, index) =>
                            _buildPeerCard(context, peers[index], theme),
                      ),
          ),
        ],
      );
    });
  }

  Widget _buildStatusBanner(
    BuildContext context,
    VnetController controller,
    VnetStatus status,
    ThemeData theme,
  ) {
    final Color dotColor;
    final String stateLabel;
    if (!status.configured) {
      dotColor = Colors.orange;
      stateLabel = '未配置组网';
    } else if (status.error != null && status.error!.isNotEmpty) {
      dotColor = Colors.redAccent;
      stateLabel = '组网异常';
    } else if (status.running) {
      dotColor = const Color(0xFF32BEA6);
      stateLabel = '已入网';
    } else {
      dotColor = Colors.amber;
      stateLabel = '正在连接...';
    }

    return Container(
      margin: const EdgeInsets.only(right: 12),
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: BoxDecoration(
        color: theme.colorScheme.surfaceVariant.withOpacity(0.45),
        borderRadius: BorderRadius.circular(10),
        border: Border.all(
          color: theme.dividerColor.withOpacity(0.5),
        ),
      ),
      child: Row(
        children: [
          Container(
            width: 10,
            height: 10,
            decoration: BoxDecoration(
              color: dotColor,
              shape: BoxShape.circle,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Wrap(
              crossAxisAlignment: WrapCrossAlignment.center,
              spacing: 12,
              runSpacing: 4,
              children: [
                Text(
                  stateLabel,
                  style: theme.textTheme.titleSmall
                      ?.copyWith(fontWeight: FontWeight.w600),
                ),
                if (status.myIpv4.isNotEmpty)
                  InkWell(
                    onTap: () {
                      Clipboard.setData(ClipboardData(text: status.myIpv4));
                      showToast('已复制本机虚拟 IP：${status.myIpv4}');
                    },
                    borderRadius: BorderRadius.circular(6),
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                          horizontal: 6, vertical: 2),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Text(
                            '本机 IP: ${status.myIpv4}',
                            style: theme.textTheme.bodyMedium?.copyWith(
                              fontFamily: 'monospace',
                              fontWeight: FontWeight.w500,
                            ),
                          ),
                          const SizedBox(width: 4),
                          const Icon(Icons.copy, size: 13),
                        ],
                      ),
                    ),
                  ),
                if (status.running && status.natType != 'Unknown')
                  Text(
                    'NAT: ${status.natType}',
                    style: theme.textTheme.bodySmall,
                  ),
                if (status.running)
                  Text(
                    '在线设备: ${status.peersCount}',
                    style: theme.textTheme.bodySmall,
                  ),
              ],
            ),
          ),
          IconButton(
            tooltip: '刷新 / 重连',
            icon: controller.loading.value
                ? const SizedBox(
                    width: 16,
                    height: 16,
                    child: CircularProgressIndicator(strokeWidth: 2),
                  )
                : const Icon(Icons.refresh, size: 18),
            onPressed: controller.loading.value
                ? null
                : () async {
                    await controller.refreshLive();
                  },
          ),
          TextButton.icon(
            onPressed: () {
              DesktopSettingPage.switch2page(SettingsTabKey.vnet);
            },
            icon: const Icon(Icons.tune, size: 16),
            label: const Text('组网设置'),
          ),
        ],
      ),
    );
  }

  Widget _buildUnconfiguredState(BuildContext context, ThemeData theme) {
    return Center(
      child: Container(
        constraints: const BoxConstraints(maxWidth: 420),
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.hub_outlined,
                size: 52, color: theme.colorScheme.primary.withOpacity(0.85)),
            const SizedBox(height: 14),
            Text(
              '尚未配置私有虚拟网络',
              style: theme.textTheme.titleMedium
                  ?.copyWith(fontWeight: FontWeight.w600),
            ),
            const SizedBox(height: 8),
            Text(
              '填写你的网络名称、密钥和固定虚拟 IP 后，同网络内的电脑会自动出现在此列表中，无需虚拟网卡驱动即可一键远程控制。',
              textAlign: TextAlign.center,
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 18),
            ElevatedButton.icon(
              onPressed: () => VnetSetupWizard.show(context),
              icon: const Icon(Icons.rocket_launch_outlined, size: 18),
              label: const Text('立即配置虚拟网络'),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildEmptyPeersState(
    BuildContext context,
    VnetStatus status,
    VnetController controller,
    ThemeData theme,
  ) {
    return Center(
      child: Container(
        constraints: const BoxConstraints(maxWidth: 420),
        padding: const EdgeInsets.all(24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.devices_other_outlined,
                size: 46, color: theme.disabledColor),
            const SizedBox(height: 12),
            Text(
              status.error != null && status.error!.isNotEmpty
                  ? '入网失败：${status.error}'
                  : '当前网络内暂无其他在线设备',
              textAlign: TextAlign.center,
              style: theme.textTheme.titleSmall,
            ),
            const SizedBox(height: 8),
            Text(
              '请确保另一台电脑也运行了 Zdesk，且填写了相同的网络名称、密钥与可用的引导/中继节点，并分配了不同的固定虚拟 IP。',
              textAlign: TextAlign.center,
              style: theme.textTheme.bodySmall,
            ),
            const SizedBox(height: 16),
            OutlinedButton.icon(
              onPressed: () => controller.restart(),
              icon: const Icon(Icons.refresh, size: 16),
              label: const Text('重新连接组网'),
            ),
          ],
        ),
      ),
    );
  }

  Widget _buildPeerCard(
    BuildContext context,
    VnetPeer peer,
    ThemeData theme,
  ) {
    final badgeColor = peer.isP2p ? const Color(0xFF2E9E76) : Colors.orange;
    final badgeText = peer.isP2p
        ? (peer.tunnelProto.isNotEmpty ? 'P2P · ${peer.tunnelProto}' : 'P2P 直连')
        : '中继';

    return Material(
      color: theme.cardColor,
      borderRadius: BorderRadius.circular(10),
      child: InkWell(
        borderRadius: BorderRadius.circular(10),
        onDoubleTap: () => connect(context, peer.ipv4),
        child: Container(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(10),
            border: Border.all(color: theme.dividerColor.withOpacity(0.6)),
          ),
          child: Row(
            children: [
              Container(
                width: 40,
                height: 40,
                decoration: BoxDecoration(
                  color: theme.colorScheme.primary.withOpacity(0.12),
                  borderRadius: BorderRadius.circular(10),
                ),
                child: Icon(
                  Icons.computer_rounded,
                  color: theme.colorScheme.primary,
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Row(
                      children: [
                        Flexible(
                          child: Text(
                            peer.hostname.isNotEmpty
                                ? peer.hostname
                                : peer.ipv4,
                            overflow: TextOverflow.ellipsis,
                            style: theme.textTheme.titleSmall?.copyWith(
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                        const SizedBox(width: 8),
                        Container(
                          padding: const EdgeInsets.symmetric(
                              horizontal: 7, vertical: 2),
                          decoration: BoxDecoration(
                            color: badgeColor.withOpacity(0.14),
                            borderRadius: BorderRadius.circular(6),
                          ),
                          child: Text(
                            badgeText,
                            style: TextStyle(
                              color: badgeColor,
                              fontSize: 11,
                              fontWeight: FontWeight.w600,
                            ),
                          ),
                        ),
                      ],
                    ),
                    const SizedBox(height: 4),
                    Row(
                      children: [
                        Text(
                          peer.ipv4,
                          style: theme.textTheme.bodySmall?.copyWith(
                            fontFamily: 'monospace',
                          ),
                        ),
                        const SizedBox(width: 12),
                        Text(
                          '${peer.latencyMs.toStringAsFixed(1)} ms',
                          style: theme.textTheme.bodySmall,
                        ),
                      ],
                    ),
                  ],
                ),
              ),
              IconButton(
                tooltip: '文件传输',
                icon: const Icon(Icons.folder_open_outlined, size: 19),
                onPressed: () =>
                    connect(context, peer.ipv4, isFileTransfer: true),
              ),
              const SizedBox(width: 4),
              ElevatedButton.icon(
                onPressed: () => connect(context, peer.ipv4),
                icon: const Icon(Icons.desktop_windows_outlined, size: 16),
                label: const Text('连接'),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

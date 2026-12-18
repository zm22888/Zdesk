import 'package:flutter/material.dart';
import 'package:get/get.dart';

import '../../common.dart';
import '../../models/vnet_model.dart';

/// Settings -> Virtual Network tab for configuring Zdesk's embedded EasyTier mesh.
class VnetSettingTab extends StatefulWidget {
  const VnetSettingTab({Key? key}) : super(key: key);

  @override
  State<VnetSettingTab> createState() => _VnetSettingTabState();
}

class _VnetSettingTabState extends State<VnetSettingTab> {
  final _networkNameCtrl = TextEditingController();
  final _networkSecretCtrl = TextEditingController();
  final _ipv4Ctrl = TextEditingController();
  final _hostnameCtrl = TextEditingController();
  final _directPortCtrl = TextEditingController();
  final _publicPeersCtrl = TextEditingController();
  final _customPeersCtrl = TextEditingController();

  bool _enabled = true;
  String _nodeMode = 'public';
  bool _enableIdMode = false;
  bool _obscureSecret = true;
  bool _loaded = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    _load();
  }

  Future<void> _load() async {
    await VnetController.to.loadConfig();
    final cfg = VnetController.to.config.value;
    if (!mounted) return;
    setState(() {
      _enabled = cfg.enabled;
      _networkNameCtrl.text = cfg.networkName;
      _networkSecretCtrl.text = cfg.networkSecret;
      _ipv4Ctrl.text = cfg.ipv4;
      _hostnameCtrl.text = cfg.hostname;
      _directPortCtrl.text = cfg.directPort.toString();
      _nodeMode = cfg.nodeMode;
      _publicPeersCtrl.text = cfg.publicPeers.join('\n');
      _customPeersCtrl.text = cfg.customPeers.join('\n');
      _enableIdMode = cfg.enableIdMode;
      _loaded = true;
    });
  }

  @override
  void dispose() {
    _networkNameCtrl.dispose();
    _networkSecretCtrl.dispose();
    _ipv4Ctrl.dispose();
    _hostnameCtrl.dispose();
    _directPortCtrl.dispose();
    _publicPeersCtrl.dispose();
    _customPeersCtrl.dispose();
    super.dispose();
  }

  Future<void> _save() async {
    final port = int.tryParse(_directPortCtrl.text.trim()) ?? 21128;
    if (port < 1 || port > 65535) {
      setState(() => _error = '直连端口必须在 1-65535 之间');
      return;
    }
    if (_enabled) {
      if (_networkNameCtrl.text.trim().isEmpty ||
          _networkSecretCtrl.text.trim().isEmpty) {
        setState(() => _error = '启用组网时，网络名称和网络密钥不能为空');
        return;
      }
      if (!VnetController.isValidVirtualIpv4(_ipv4Ctrl.text)) {
        setState(() => _error = '虚拟 IP 格式不正确，例如 10.144.0.1 或 10.144.0.1/24');
        return;
      }
    }

    setState(() => _error = null);
    final cfg = VnetConfig(
      enabled: _enabled,
      networkName: _networkNameCtrl.text.trim(),
      networkSecret: _networkSecretCtrl.text.trim(),
      ipv4: _ipv4Ctrl.text.trim(),
      hostname: _hostnameCtrl.text.trim(),
      nodeMode: _nodeMode,
      publicPeers: VnetController.parsePeersInput(_publicPeersCtrl.text),
      customPeers: VnetController.parsePeersInput(_customPeersCtrl.text),
      directPort: port,
      enableIdMode: _enableIdMode,
    );

    final err = await VnetController.to.saveConfig(cfg);
    if (!mounted) return;
    if (err != null) {
      setState(() => _error = err);
    } else {
      showToast('组网配置已保存并重新连接');
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final controller = VnetController.to;

    if (!_loaded) {
      return const Center(child: CircularProgressIndicator());
    }

    return SingleChildScrollView(
      padding: const EdgeInsets.all(20),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Row(
            children: [
              Icon(Icons.hub_outlined, color: theme.colorScheme.primary),
              const SizedBox(width: 8),
              Text(
                'Zdesk 私有虚拟网络（内置 EasyTier · 纯用户态免驱动）',
                style: theme.textTheme.titleMedium
                    ?.copyWith(fontWeight: FontWeight.w600),
              ),
            ],
          ),
          const SizedBox(height: 12),
          Obx(() {
            final st = controller.status.value;
            return Container(
              padding: const EdgeInsets.all(12),
              decoration: BoxDecoration(
                color: theme.colorScheme.surfaceVariant.withOpacity(0.4),
                borderRadius: BorderRadius.circular(8),
              ),
              child: Row(
                children: [
                  Icon(
                    st.running
                        ? Icons.check_circle_outline
                        : Icons.info_outline,
                    color: st.running ? const Color(0xFF32BEA6) : Colors.orange,
                    size: 18,
                  ),
                  const SizedBox(width: 8),
                  Expanded(
                    child: Text(
                      st.running
                          ? '运行中 · 虚拟 IP: ${st.myIpv4} · 在线设备: ${st.peersCount} · NAT: ${st.natType}'
                          : (st.error?.isNotEmpty == true
                              ? '未运行 · 错误: ${st.error}'
                              : '未运行（保存有效配置后自动入网）'),
                      style: theme.textTheme.bodySmall,
                    ),
                  ),
                  TextButton.icon(
                    onPressed: controller.loading.value
                        ? null
                        : () => controller.restart(),
                    icon: const Icon(Icons.refresh, size: 16),
                    label: const Text('重连'),
                  ),
                ],
              ),
            );
          }),
          const SizedBox(height: 16),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('启用内置 EasyTier 组网'),
            subtitle: const Text('纯用户态 no-tun 模式，无需管理员权限，不创建虚拟网卡'),
            value: _enabled,
            onChanged: (v) => setState(() => _enabled = v),
          ),
          const Divider(),
          const SizedBox(height: 12),
          TextField(
            controller: _networkNameCtrl,
            decoration: const InputDecoration(
              labelText: '网络名称',
              hintText: '同一私有网络下的所有设备填相同的名称',
              border: OutlineInputBorder(),
              isDense: true,
            ),
          ),
          const SizedBox(height: 12),
          TextField(
            controller: _networkSecretCtrl,
            obscureText: _obscureSecret,
            decoration: InputDecoration(
              labelText: '网络密钥（本地加密存储）',
              border: const OutlineInputBorder(),
              isDense: true,
              suffixIcon: IconButton(
                icon: Icon(
                  _obscureSecret ? Icons.visibility : Icons.visibility_off,
                  size: 18,
                ),
                onPressed: () =>
                    setState(() => _obscureSecret = !_obscureSecret),
              ),
            ),
          ),
          const SizedBox(height: 12),
          Row(
            children: [
              Expanded(
                flex: 3,
                child: TextField(
                  controller: _ipv4Ctrl,
                  decoration: const InputDecoration(
                    labelText: '本机固定虚拟 IP',
                    hintText: '10.144.0.1 或 10.144.0.1/24',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                flex: 2,
                child: TextField(
                  controller: _hostnameCtrl,
                  decoration: const InputDecoration(
                    labelText: '设备显示名（可选）',
                    hintText: '留空默认系统主机名',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
              ),
              const SizedBox(width: 12),
              Expanded(
                flex: 2,
                child: TextField(
                  controller: _directPortCtrl,
                  keyboardType: TextInputType.number,
                  decoration: const InputDecoration(
                    labelText: '直连端口',
                    hintText: '默认 21128',
                    border: OutlineInputBorder(),
                    isDense: true,
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 18),
          Text(
            '打洞 / 中继引导节点',
            style: theme.textTheme.titleSmall
                ?.copyWith(fontWeight: FontWeight.w600),
          ),
          const SizedBox(height: 8),
          Wrap(
            spacing: 8,
            children: [
              ChoiceChip(
                label: const Text('使用公共节点'),
                selected: _nodeMode == 'public',
                onSelected: (_) => setState(() => _nodeMode = 'public'),
              ),
              ChoiceChip(
                label: const Text('使用自建服务器'),
                selected: _nodeMode == 'custom',
                onSelected: (_) => setState(() => _nodeMode = 'custom'),
              ),
              ChoiceChip(
                label: const Text('两者同时使用'),
                selected: _nodeMode == 'both',
                onSelected: (_) => setState(() => _nodeMode = 'both'),
              ),
            ],
          ),
          const SizedBox(height: 12),
          if (_nodeMode == 'public' || _nodeMode == 'both') ...[
            TextField(
              controller: _publicPeersCtrl,
              maxLines: 3,
              decoration: const InputDecoration(
                labelText: '公共引导节点地址（每行一个）',
                hintText: 'tcp://<公共节点>:11010\nudp://<公共节点>:11010',
                border: OutlineInputBorder(),
                isDense: true,
              ),
            ),
            const SizedBox(height: 12),
          ],
          if (_nodeMode == 'custom' || _nodeMode == 'both') ...[
            TextField(
              controller: _customPeersCtrl,
              maxLines: 3,
              decoration: const InputDecoration(
                labelText: '自建服务器节点地址（每行一个）',
                hintText: 'tcp://<你的公网IP或域名>:11010\nudp://<你的公网IP或域名>:11010',
                border: OutlineInputBorder(),
                isDense: true,
              ),
            ),
            const SizedBox(height: 12),
          ],
          const Divider(),
          SwitchListTile(
            contentPadding: EdgeInsets.zero,
            title: const Text('启用原版 ID 服务器模式（备用）'),
            subtitle: const Text('默认关闭：仅允许通过 Zdesk 虚拟网络直连，不向外部 ID 服务器注册'),
            value: _enableIdMode,
            onChanged: (v) => setState(() => _enableIdMode = v),
          ),
          if (_error != null) ...[
            const SizedBox(height: 8),
            Text(
              _error!,
              style: TextStyle(color: theme.colorScheme.error, fontSize: 13),
            ),
          ],
          const SizedBox(height: 16),
          Obx(
            () => ElevatedButton.icon(
              onPressed: controller.loading.value ? null : _save,
              icon: controller.loading.value
                  ? const SizedBox(
                      width: 14,
                      height: 14,
                      child: CircularProgressIndicator(strokeWidth: 2),
                    )
                  : const Icon(Icons.save_outlined, size: 18),
              label: const Text('保存配置并重连'),
            ),
          ),
        ],
      ),
    );
  }
}

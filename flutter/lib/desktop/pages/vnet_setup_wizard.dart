import 'package:flutter/material.dart';

import '../../models/vnet_model.dart';

/// First-run setup dialog that collects Zdesk's EasyTier virtual network
/// credentials without hardcoding any secrets in the binary.
class VnetSetupWizard extends StatefulWidget {
  const VnetSetupWizard({Key? key}) : super(key: key);

  static Future<bool?> show(BuildContext context) {
    return showDialog<bool>(
      context: context,
      barrierDismissible: false,
      builder: (_) => const VnetSetupWizard(),
    );
  }

  @override
  State<VnetSetupWizard> createState() => _VnetSetupWizardState();
}

class _VnetSetupWizardState extends State<VnetSetupWizard> {
  final _networkNameCtrl = TextEditingController();
  final _networkSecretCtrl = TextEditingController();
  final _ipv4Ctrl = TextEditingController(text: '10.144.0.1');
  final _hostnameCtrl = TextEditingController();
  final _peersCtrl = TextEditingController();

  String _nodeMode = 'public';
  bool _obscureSecret = true;
  bool _saving = false;
  String? _error;

  @override
  void initState() {
    super.initState();
    final current = VnetController.to.config.value;
    if (current.networkName.isNotEmpty) {
      _networkNameCtrl.text = current.networkName;
    }
    if (current.networkSecret.isNotEmpty) {
      _networkSecretCtrl.text = current.networkSecret;
    }
    if (current.ipv4.isNotEmpty) {
      _ipv4Ctrl.text = current.ipv4;
    }
    if (current.hostname.isNotEmpty) {
      _hostnameCtrl.text = current.hostname;
    }
    _nodeMode = current.nodeMode;
    final initialPeers =
        _nodeMode == 'custom' ? current.customPeers : current.publicPeers;
    if (initialPeers.isNotEmpty) {
      _peersCtrl.text = initialPeers.join('\n');
    }
  }

  @override
  void dispose() {
    _networkNameCtrl.dispose();
    _networkSecretCtrl.dispose();
    _ipv4Ctrl.dispose();
    _hostnameCtrl.dispose();
    _peersCtrl.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final name = _networkNameCtrl.text.trim();
    final secret = _networkSecretCtrl.text.trim();
    final ipv4 = _ipv4Ctrl.text.trim();
    final peers = VnetController.parsePeersInput(_peersCtrl.text);

    if (name.isEmpty) {
      setState(() => _error = '请填写网络名称（所有需要互通的电脑填同一个名称）');
      return;
    }
    if (secret.isEmpty) {
      setState(() => _error = '请填写网络密钥（用于端到端加密组网流量）');
      return;
    }
    if (!VnetController.isValidVirtualIpv4(ipv4)) {
      setState(() => _error = '虚拟 IP 格式不正确，例如 10.144.0.1 或 10.144.0.1/24');
      return;
    }

    setState(() {
      _saving = true;
      _error = null;
    });

    final current = VnetController.to.config.value;
    final updated = VnetConfig(
      enabled: true,
      networkName: name,
      networkSecret: secret,
      ipv4: ipv4,
      hostname: _hostnameCtrl.text.trim(),
      nodeMode: _nodeMode,
      publicPeers: _nodeMode == 'custom' ? current.publicPeers : peers,
      customPeers: _nodeMode == 'custom' ? peers : current.customPeers,
      directPort: current.directPort,
      enableIdMode: current.enableIdMode,
    );

    final err = await VnetController.to.saveConfig(updated);
    if (!mounted) return;
    if (err != null) {
      setState(() {
        _saving = false;
        _error = err;
      });
    } else {
      Navigator.of(context).pop(true);
    }
  }

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return AlertDialog(
      title: Row(
        children: [
          Icon(Icons.hub_outlined, color: theme.colorScheme.primary),
          const SizedBox(width: 10),
          const Text('配置 Zdesk 私有虚拟网络'),
        ],
      ),
      content: SizedBox(
        width: 480,
        child: SingleChildScrollView(
          child: Column(
            mainAxisSize: MainAxisSize.min,
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'Zdesk 内置纯用户态 EasyTier 组网（无需安装虚拟网卡驱动或管理员权限）。\n'
                '在每台电脑上填写相同的网络名称与密钥，并分配不同的固定虚拟 IP，即可一键直连。',
                style: theme.textTheme.bodySmall,
              ),
              const SizedBox(height: 16),
              TextField(
                controller: _networkNameCtrl,
                decoration: const InputDecoration(
                  labelText: '网络名称 *',
                  hintText: '例如：my-zdesk-net',
                  border: OutlineInputBorder(),
                  isDense: true,
                ),
              ),
              const SizedBox(height: 12),
              TextField(
                controller: _networkSecretCtrl,
                obscureText: _obscureSecret,
                decoration: InputDecoration(
                  labelText: '网络密钥 *',
                  hintText: '自定义强密码，不会硬编码在程序中',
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
                        labelText: '本机固定虚拟 IP *',
                        hintText: '10.144.0.1（每台电脑不同）',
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
                        labelText: '设备名称（可选）',
                        hintText: '默认系统主机名',
                        border: OutlineInputBorder(),
                        isDense: true,
                      ),
                    ),
                  ),
                ],
              ),
              const SizedBox(height: 12),
              Row(
                children: [
                  const Text('引导/中继节点模式：'),
                  const SizedBox(width: 8),
                  DropdownButton<String>(
                    value: _nodeMode,
                    items: const [
                      DropdownMenuItem(value: 'public', child: Text('公共节点')),
                      DropdownMenuItem(value: 'custom', child: Text('自建节点')),
                      DropdownMenuItem(value: 'both', child: Text('两者同时')),
                    ],
                    onChanged: (v) {
                      if (v != null) setState(() => _nodeMode = v);
                    },
                  ),
                ],
              ),
              const SizedBox(height: 8),
              TextField(
                controller: _peersCtrl,
                maxLines: 3,
                decoration: const InputDecoration(
                  labelText: '引导/中继节点地址（每行一个）',
                  hintText: '粘贴你正在使用的 EasyTier 公共节点或自建节点，例如：\ntcp://node.example.com:11010\nudp://node.example.com:11010',
                  border: OutlineInputBorder(),
                  isDense: true,
                ),
              ),
              if (_error != null) ...[
                const SizedBox(height: 12),
                Text(
                  _error!,
                  style: TextStyle(color: theme.colorScheme.error, fontSize: 13),
                ),
              ],
            ],
          ),
        ),
      ),
      actions: [
        TextButton(
          onPressed: _saving ? null : () => Navigator.of(context).pop(false),
          child: const Text('稍后配置'),
        ),
        ElevatedButton.icon(
          onPressed: _saving ? null : _submit,
          icon: _saving
              ? const SizedBox(
                  width: 14,
                  height: 14,
                  child: CircularProgressIndicator(strokeWidth: 2),
                )
              : const Icon(Icons.check, size: 16),
          label: const Text('保存并入网'),
        ),
      ],
    );
  }
}

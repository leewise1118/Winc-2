# Winc 手机桥接开发验证

专属分支 feat/mobile-bridge 从 integration/agent-panel 的 89183632266cda604d6a957e1d74dcfd5422e987 开始。手机仓库内的 winc-protocol 1.0.0 来自 1cea96d0b。修改协议时同步源码、样例和版本，并在两端运行兼容测试。

## 本地模拟

在 Winc 仓库根目录使用交互式终端。

```powershell
cargo test --locked -j 1 -p winc-protocol -p winc-bridge --all-targets
cargo run --locked -p winc-bridge --example mock -- --control
```

省略 `--control` 为只读。服务只监听 127.0.0.1:47881，不读取工作区或启动 Agent。终端显示一次性密钥，请勿转发或录屏。两分钟内用原生客户端向 /v1/pair 提交 JSON，字段为 key 和 device。核对终端显示的设备名后输入 approve 或 deny。输入 key 重新签发，revoke 撤销所有模拟设备，quit 退出。禁止将端口暴露到公网。

用配对响应中的 token 作为 Authorization Bearer 凭据连接 /v1/session。首帧发送 hello，v 为 1。重连带上 epoch 和 after，先消费重放事件，再校验 ready 的序号。ready 带 snapshot 时替换旧消息。命令确认丢失时用 command.status 查询，禁止自动重发。

## 接入边界

连接任务将命令放入容量 64 的队列并唤醒桌面。主线程必须在当前共享实例内限量调用 Bridge::process，不能跨工作区复用队列。关闭时调用 Bridge::close 并终止监听任务。权限在每条控制命令执行时复核。桌面保留唯一的 ACP 事件消费者，仅发布当前会话的结构化摘要。工具原始数据、权限选项和 stderr 不得传给手机。

## 验收记录

本地套接字测试使用回环 HTTP 和 WS。Tailscale Serve 的私网 DNS、HTTPS 系统证书、WSS 升级、ACL 和 Funnel 关闭情况须在目标环境另行检查。尚未在真机验证中文输入、后台恢复、双端真实 ACP 发送和停止、Git、Diff、图片或撤销。模拟服务不能作为这些项目的通过记录。

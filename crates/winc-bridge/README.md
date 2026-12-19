# Winc 手机桥接开发验证

专属分支 feat/mobile-bridge 从 integration/agent-panel 的 89183632266cda604d6a957e1d74dcfd5422e987 开始。手机仓库内的 winc-protocol 1.0.0 来自 1cea96d0b。修改协议时同步源码、样例和版本，并在两端运行兼容测试。

## 在 Windows 构建和联调

桌面集成了 ACP 异步客户端 47193c3e1 和 Agent Panel bf8eeba22。使用 Windows x64、MSVC、Rust 1.98.0 和 PowerShell，在本分支根目录执行以下命令。路径参数指向单独检出的手机仓库。已缓存全部依赖时可追加 `-Offline`。

```powershell
./crates/winc-bridge/build.ps1 -Mobile D:/Application/PDE/SourceCode/WincMobile
```

脚本逐项测试协议、桥接、ACP、图片和临时仓库，检查两份协议源码和 JSONL，运行跨进程回环测试，最后构建 `target/debug/winc.exe` 并打印 SHA-256。省略 Mobile 时跳过两仓库比对和联调。串行编译并关闭调试符号以降低内存占用。只运行跨仓库联调时执行 `./crates/winc-bridge/test-mobile.ps1 -Mobile D:/Application/PDE/SourceCode/WincMobile`。先退出占用 47881 的模拟服务。

联调使用 Windows 手机客户端测试程序，经一次性私有管道传递配对信息。电脑使用 AsyncClient 启动模拟 ACP 子进程，核对 initialize、session/new、仅含中文纯文本的 session/prompt、流式通知和 session/cancel。第一段后客户端主动断开，第二次连接按游标重放，确认无重复，再等待 ACP 返回 cancelled。此测试不启动桌面图形界面或真实模型。

## 真实共享

1. 两端先登录同一受控 tailnet。管理员须确认 ACL 只允许受信任的手机访问此电脑的 TCP 443，启用 MagicDNS 和 HTTPS 证书，禁用 Funnel。应用无法代替管理员审核 ACL。
2. 用 `tailscale serve status --json` 和 `tailscale funnel status` 核对已有配置。如果 443 或根路径已占用，先协调配置，勿重置现有服务。仅在端口空闲且获得网络配置授权后，可运行 `tailscale serve --bg --https=443 http://127.0.0.1:47882`。桥接只监听回环地址，启动时用系统 curl 验证私网证书和 WebSocket 升级，每十秒复查 Serve 配置。检查失败会关闭共享。
3. 打开本地 Git 根目录，连接 Agent，空闲后在 Agent 菜单选择「共享到手机」。核对工作区和敏感信息提示，优先使用只读模式。选择「允许发送与停止」会让手机通过 Agent 按其已有授权执行命令和修改文件。仅同步共享开始后的当前会话。权限审批始终留在桌面。
4. 复制配对信息，在手机粘贴后于两分钟内核对设备并确认。不要保存或截屏密钥。手机端配对和 APK 构建见 WincMobile 的 README。管理菜单可撤销单个设备或关闭全部共享。关闭不会停止电脑任务，也不会修改 Serve 配置。退出、换工作区或重建会话后需要重新授权。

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

2026-12-20，Windows x64。本地测试通过的范围如下。

- 协议样例和非法请求、配对过期和限速、令牌撤销、Origin 拒绝、只读限制、请求去重、忙时拒绝、停止轮次隔离、消息合并、快照历史和事件淘汰。对 12 MiB 模拟响应在开始下载后撤销，验证接收提前结束、排队的停止请求失效且无法再次连接。
- 临时 Git 仓库验证无 HEAD、同一路径两组修改、未跟踪文件只列名称、敏感文件过滤、提交历史、变更后版本失效、重命名和两组删除。另测万行分页、三行上下文、二进制拒绝和 Windows 目录联接越界。早期运行发生过 Git 超时或缺失状态输出，现对缺少分支头的状态结果重读一次，仍异常则返回错误。完整脚本最终一轮仓库测试用时 71.54 秒，尚未排除机器负载下的间歇性失败。
- 图片单测验证长边 480/1600、丢弃 PNG 文本元数据、限制像素与格式。跨仓库脚本使用 WincMobile 0a3f012 和模拟 ACP 子进程，完成中文发送、断开重放和停止。以上均未使用真实 Agent 凭据。

真机验收时记录两端提交、构建 SHA-256、手机型号、Android 版本、输入法、Tailscale 版本及 ACL 核对结果。按顺序执行以下操作，逐项记录预期、实测和失败现象。禁止记录正文、令牌或配对密钥。

1. 用独立 CPUI 诊断包验证中文输入、键盘避让、长列表、系统返回和切后台。在隔离的测试设备上将 Serve 指向 47881 模拟服务，验证 HTTPS 配对、WSS 握手和撤销。退出模拟服务，恢复 47882 桌面映射。
2. 真实 Agent 空闲时开启只读共享，检查手机无法发送和批准。电脑提交一轮，手机读历史、锁屏、切换网络再恢复，核对文本连续且无重复。重启桌面后确认旧令牌失效。
3. 重新开启控制共享。电脑输入未提交草稿并选区，手机发送中文指令。核对同一轮次、桌面草稿不变、双端同时提交只接受一次。遇审批由电脑决定。手机二次确认停止并等待真实结束，再发下一轮。
4. 检查磁盘 Git 分组、历史翻页、冲突文件、单栏分页和图片双指缩放。读取大文件时停止生成，下载时撤销设备，确认资源和控制命令失效、电脑任务未被撤销动作停止。

本地套接字测试使用回环 HTTP 和 WS。Tailscale Serve 的私网 DNS、HTTPS 系统证书、WSS 升级、ACL 和 Funnel 关闭情况须在目标环境另行检查。尚未在真机验证中文输入、后台恢复、双端真实 ACP 发送和停止、Git、Diff、图片或撤销。模拟服务不能作为这些项目的通过记录。

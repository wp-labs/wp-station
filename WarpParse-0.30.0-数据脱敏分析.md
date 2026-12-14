# WarpParse 0.30.0 数据脱敏能力分析

> 分析依据：[v0.30.0-alpha 发布页](https://github.com/wp-labs/warp-parse/releases/tag/v0.30.0-alpha)、本地 `/Users/wensiwei/Projects/warp-parse` 的 `CHANGELOG.md`，以及该版本锁定的 `wp-motor 1.30.0` 源码。本文件仅分析现有能力，不涉及 Station 改造。

## 能力与适用场景

脱敏写在 OML 字段赋值的 pipe 中，由规则决定哪些**输出字段**需要处理。同一输入值如果输出为多个字段，应分别检查这些输出字段；升级程序本身不会自动脱敏已有规则。

| 操作符 | 功能 | 典型用途 |
| --- | --- | --- |
| `mask(kind)` | 按数据类型遮盖或替换 | 给人查看时保留部分手机号、邮箱等；将 IP 映射到合法的保留地址 |
| `hash()` | 使用 HMAC 产生稳定且不可还原的摘要 | 在不保留原值的情况下做等值关联、分组 |
| `tokenize()` | 生成可通过独立工具还原的令牌 | 确有授权还原需求的字段 |
| `remove` | 删除目标输出字段 | 密码、密钥等不应进入输出的数据 |

`mask` 支持 `ip`、`mobile`、`id_card`、`mail`、`domain`、`name`、`address`、`company`、`keymsg`、`text`。`hash` 支持 HMAC-SHA-256（默认）、SHA-1、MD5，可选择 `hex` 或 `base64url` 编码及截断长度。`tokenize` 默认使用 AES-GCM，默认前缀是 `tok:v1:`。`mask(ip)` 的默认地址池为 IPv4 `240.0.0.0/4`、IPv6 `2001:db8::/32`，映射结果仍为合法 IP，可继续进行等值关联；更换盐值会改变映射结果。

操作符也可用在 `object { ... }` 内、批量目标字段，以及 `fmt`、`match`、`select` 等表达式之后。`remove` 是 pipe 的终止操作，不能继续接其他转换。

## 最小 OML 示例

```oml
name : privacy_example
---
src_ip      : ip    = read(src_ip) | mask(ip) ;
phone       : chars = read(phone) | mask(mobile, keep_last:4) ;
email       : chars = read(email) | mask(mail) ;
user_digest : chars = read(user_id) | hash(sha256) ;
user_token  : chars = read(user_id) | tokenize() ;
password    : chars = read(password) | remove ;
```

常见可选参数包括 `mask(mobile, keep_last:4, char:'#')`、`mask(mail, keep_domain:false)`、`mask(domain, keep_levels:1)`、`mask(text, placeholder:'<hidden>')`、`hash(sha256, encoding:base64url, truncate:8)`、`tokenize(prefix:'tok:v2:')`。并非每种 `mask` 都接受相同的参数，具体参数由 `kind` 决定。无需在 OML 中指定密钥名；`salt:`、`key:` 参数已不被接受。

## 密钥与运行方式

WarpParse 从 `.warp_parse/sec_key.toml` 的 `sec_pii_salt`、`sec_pii_key` 读取密钥；`mask(ip)` 和 `hash()` 使用前者，`tokenize()` 使用后者。例如：

```toml
sec_pii_salt = "<稳定且保密的随机盐值>"
sec_pii_key = "<32 字节密钥的十六进制或 Base64 编码>"
```

启动时读取该文件并把密钥注册给 OML 引擎；OML 和 `wparse.toml` 无需再增加密钥配置。运行同一组规则的实例应使用相同的密钥材料，才能得到一致的 IP 映射、摘要，并正确还原旧令牌。密钥应按部署机密管理，不能放进规则仓库、Station 页面或日志。`tokenize` 密钥可用 32 字节十六进制或 Base64 文本；源码也接受原始文本，但生产使用随机 32 字节密钥更合适。

## 失败行为与边界

- 密钥缺失或为空、输入类型错误时采用不泄露原值的行为。字符字段通常输出 `[REDACTED]`；如果目标字段声明为 `ip`，占位文本无法转换为 IP，该目标字段会被省略。
- `mask(ip, allow_unsalted:true)` 允许无盐映射，仅适合开发验证；正式规则应提供 `sec_pii_salt`。
- `remove` 删除的是目标输出字段。若原值又被赋给其他输出字段，其他字段仍需分别处理。
- 脱敏位于 OML 转换过程；应按实际数据流检查 OML 之前的原始日志、旁路输出及调试路径是否仍承载敏感值。不能只凭启用新版程序就认定全链路已脱敏。
- 哈希和 IP 映射依赖稳定的盐值。轮换盐值后，历史和新数据的等值关联结果会变化；令牌密钥轮换则需要考虑旧令牌的还原能力。

## 对 wp-station 的含义

现阶段可以直接在现有 OML 文件中编写和发布这些规则，不需要先新增 Station 后端接口。后续若要在 Station 提供辅助能力，优先考虑 OML 编辑器语法高亮、参数提示和沙盒样例验证；密钥仍由 WarpParse 的部署环境管理。Station 的规则保存、Gitea 同步、草稿发布链路无需因本功能改变。

## 源码依据

- `/Users/wensiwei/Projects/warp-parse/CHANGELOG.md`：0.30.0 的功能和配置说明。
- `/Users/wensiwei/Projects/warp-parse/src/lib.rs`、`src/wparse/main.rs`：密钥文件读取和启动入口。
- Cargo 锁定的 `wp-motor 1.30.0` 中 `crates/wp-oml/src/privacy.rs`、`src/facade/engine.rs`：密钥注册。
- 同一依赖中的 `crates/wp-oml/src/parser/privacy_prm.rs`、`crates/wp-oml/tests/privacy_operators.rs`：参数语法、具体输出和失败行为。

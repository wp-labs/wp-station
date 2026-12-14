# WarpRule OML 需要关注的脱敏字段

依据《WarpParse-0.30.0-数据脱敏分析.md》、当前 `warp-rule/models/oml` 字段及安全日志分析用途整理。本文只列已处理的字段及对应方法；保持原样的字段不再列清单。

## 判断原则

只有**明确的认证秘密值**，才在标准化输出中使用 `remove`。本次对独立的手机号和邮箱字段使用 `mask()`；原始证据和网络分析字段不因本次改动改变。若后续调查依赖手机号或邮箱原值，应另行设计受控原文访问。

[GB/T 22239—2019](https://openstd.samr.gov.cn/bzgk/std/newGbInfo?hcno=BAFB47E8874764186BDB7865E8344DAF)为现行等保基本要求；[政府网站公开的标准文本](https://gxxxzx.gxzf.gov.cn/szjcss/P020230506405491593407.pdf)中的三级要求强调审计可用、个人信息按业务必要采集保存及防止未授权访问。[《个人信息保护法》第六条、第五十一条](https://www.miit.gov.cn/zwgk/zcwj/flfg/art/2022/art_04a0f1fb5df244e39688fd5372623a8d.html)要求处理范围必要，并采取分类、权限和相应安全措施。这些要求**不能解释成安全分析字段一律在 OML 中脱敏**。保留必要原文并控制读取、导出，是结合当前用途的实施判断。

## 本次已处理字段

| 字段 | 方法 | 范围 |
| --- | --- | --- |
| `access_pwd`、`session_token` | `remove` | 接口访问日志、深信服 EDR 安全事件 |
| `cookie`、`set_cookie` | `remove` | 深信服探针 HTTP 会话的独立凭据字段；其他 HTTP 字段保持原样 |
| `user_mobile_phone_number` | `mask(mobile, keep_last:4)` | 天擎移动存储客户端日志 |
| `user_email` | `mask(mail)` | 天擎移动存储客户端日志 |
| `email_from`、`email_to` | `mask(mail)` | 深信服 EDR 安全事件中的邮件对象 |
| `mailfrom`、`from`、`to`、`cc`、`bcc` | `mask(mail)` | 深信服探针 SMTP、POP3、IMAP 邮件对象；`bcc` 位于扩展字段 |
| `from`、`to` | `mask(mail)` | 天擎邮件附件传输日志 |

邮件对象中的收件人数组保持原有结构，先计算单个地址的脱敏值，再写入数组。当前样本中的 `to`、`cc` 是单地址字符串；如果后续来源会传多个地址组成的字符串，需要先拆分后逐个脱敏。

## 什么时候用哪个方法

| 方法 | 在这些字段上的适用场景 |
| --- | --- |
| `remove` | 密码、可用会话 token 等**独立凭据值**，且标准化输出无需原值。 |
| `mask(mobile)`、`mask(mail)` | 独立手机号或邮箱输出。当前实现直接改变标准化事件中的值。 |
| `hash()` | 电话、邮箱或 token 只需等值分组，不需要从摘要还原；可作为新增摘要字段。 |
| `tokenize()` | 确实需要按授权流程还原值，且能管理 `sec_pii_key` 与还原权限。当前样例没有字段使用它。 |

`mask()`、`hash()` 的输出不能代替字段权限、访问审计、传输和存储保护。同一秘密若存在于多个标准化字段，只处理其中一个字段不会处理其余副本。

## OML 示例

### 凭据值不进入标准化输出

```oml
access_pwd = read(access_pwd) | remove;
session_token = read(session_token) | remove;
cookie = read(cookie) | remove;
set_cookie = read(set_cookie) | remove;
```

以上两个字段已经修改。

### 手机号和邮箱字段

```oml
user_mobile_phone_number = read(user_mobile_phone_number) | mask(mobile, keep_last:4);
user_email = read(user_email) | mask(mail);
```

标准化输出变为脱敏值。需要精确调查原值时，应从受控原始证据获取，或另行设计按权限提供原值的方案。

### 仅需等值关联的副本

```oml
user_email_digest = read(user_email) | hash(sha256);
user_mobile_digest = read(user_mobile_phone_number) | hash(sha256);
```

摘要不替代原文；各 WarpParse 实例应使用稳定一致的 `sec_pii_salt`。若原值仍在同一低权限输出中，单加摘要不构成脱敏。

## 验证结果

`wpadm check --what oml --only-fail` 通过。将 `data/in_dat/**/gen.dat` 去重后的 488 条原始样本放入临时工程执行 `wparse batch`：471 条业务输出、17 条 `ignore` 输出，`error.dat`、`miss.dat`、`default.dat` 均为 0；抽查非空邮箱均出现遮盖符号，没有 `[REDACTED]` 占位。本轮未改动原始样本和仓库已有的追加输出文件。

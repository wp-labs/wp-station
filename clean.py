#!/usr/bin/env python3
"""
clean.py — 清理开发环境（本地用）
  1. 删除 tmp、coverage 报告和四个远端仓库的本地 clone
  2. 清空数据库（PostgreSQL 删除表，SQLite 删除数据库文件）

不会删除任何远端 Git 仓库。Station 通过 Git transport 使用 Gitea/CNB，远端仓库不属于本机清理范围。

依赖：PostgreSQL 模式下需要 pip install psycopg2-binary
"""

import shutil
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # pragma: no cover
    import tomli as tomllib

# ── 配置 ─────────────────────────────────────────────────────────
SCRIPT_DIR = Path(__file__).parent.resolve()
CONFIG_PATH = SCRIPT_DIR / "config" / "config.toml"

DB_HOST     = "localhost"
DB_PORT     = 5432
DB_NAME     = "wp-station"
DB_USER     = "postgres"
DB_PASS     = "123456"

LOCAL_DIRS = [
    "tmp",
    "coverage",
    # Station 直接克隆四个远端 Git 仓库到这里；只删本地工作副本，不触碰远端。
    "git_repos",
]

DROP_TABLES = [
    'public.assist_tasks',
    'public.devices',
    'public.operation_log',
    'public.performance_results',
    'public.performance_tasks',
    'public.release_git_targets',
    'public.release_restore_jobs',
    'public.release_targets',
    'public.releases',
    'public.sandbox_runs',
    'public.seaql_migrations',
    'public.workspace_git_locks',
    'public.workspace_git_sync_states',
]

# ── 颜色输出 ─────────────────────────────────────────────────────
def info(msg):  print(f"\033[0;32m[INFO]\033[0m  {msg}")
def warn(msg):  print(f"\033[1;33m[WARN]\033[0m  {msg}")
def error(msg): print(f"\033[0;31m[ERR] \033[0m  {msg}")


def prune_empty_parent_dirs(path: Path, stop_at: Path):
    current = path
    while current != stop_at:
        if not current.exists() or not current.is_dir():
            current = current.parent
            continue

        try:
            current.rmdir()
            info(f"已删除空目录: {current}")
        except OSError:
            break

        current = current.parent


def load_config():
    if not CONFIG_PATH.exists():
        warn(f"配置文件不存在，使用默认数据库配置: {CONFIG_PATH}")
        config = {}
    else:
        try:
            with CONFIG_PATH.open("rb") as f:
                config = tomllib.load(f)
        except Exception as exc:
            warn(f"读取配置文件失败，使用默认数据库配置: {exc}")
            config = {}

    # 与 Station 一致：本机配置覆盖仓库默认配置；其中的 Git 凭据不会被打印或使用。
    local_config_path = SCRIPT_DIR / "config" / "config.local.toml"
    if local_config_path.exists():
        try:
            with local_config_path.open("rb") as f:
                local_config = tomllib.load(f)
            for section, values in local_config.items():
                if isinstance(values, dict) and isinstance(config.get(section), dict):
                    config[section].update(values)
                else:
                    config[section] = values
        except Exception as exc:
            warn(f"读取本机配置失败，忽略 {local_config_path}: {exc}")
    return config


def resolve_sqlite_path(database_url: str) -> Path | None:
    raw = (database_url or "").strip()
    if not raw.startswith("sqlite:"):
        return None

    sqlite_path = raw.removeprefix("sqlite://")
    if sqlite_path == raw:
        sqlite_path = raw.removeprefix("sqlite:")

    if not sqlite_path:
        return None

    path = Path(sqlite_path)
    if path.is_absolute():
        return path
    return (SCRIPT_DIR / path).resolve()


def cleanup_sqlite_database(database_url: str):
    db_path = resolve_sqlite_path(database_url)
    if not db_path:
        error(f"无法解析 SQLite 数据库路径: {database_url}")
        return

    targets = [db_path, Path(f"{db_path}-shm"), Path(f"{db_path}-wal")]
    for target in targets:
        if target.exists():
            target.unlink()
            info(f"已删除 SQLite 文件: {target}")
        else:
            warn(f"SQLite 文件不存在，跳过: {target}")

    prune_empty_parent_dirs(db_path.parent, SCRIPT_DIR)
    if any(target.exists() for target in targets):
        warn("SQLite 数据库文件未完全清理，请检查文件占用情况")
    else:
        info("SQLite 数据库文件已清理完成")

# ─────────────────────────────────────────────────────────────────
# 1. 删除本地目录
# ─────────────────────────────────────────────────────────────────
def step_delete_dirs():
    info("=== 1/2 删除本地目录 ===")
    for name in LOCAL_DIRS:
        target = SCRIPT_DIR / name
        if target.is_symlink():
            target.unlink()
            info(f"已删除本地目录链接: {target}")
        elif target.is_dir():
            shutil.rmtree(target)
            info(f"已删除: {target}")
            prune_empty_parent_dirs(target.parent, SCRIPT_DIR)
        else:
            warn(f"目录不存在，跳过: {target}")

# ─────────────────────────────────────────────────────────────────
# 2. 清空数据库表
# ─────────────────────────────────────────────────────────────────
def step_drop_tables():
    info("=== 2/2 清空数据库表 ===")
    config = load_config()
    database = config.get("database", {})
    database_url = str(database.get("url", "")).strip()

    if database_url.startswith("sqlite:"):
        info("检测到 SQLite 数据库，改为清理数据库文件")
        cleanup_sqlite_database(database_url)
        return

    try:
        import psycopg2
    except ImportError:
        error("缺少 psycopg2，请先执行: pip install psycopg2-binary")
        return

    try:
        if database_url.startswith(("postgres://", "postgresql://")):
            conn = psycopg2.connect(database_url)
        elif database_url and not database_url.startswith(("sqlite:",)):
            error(f"不支持的数据库 URL scheme: {database_url.split(':', 1)[0]}")
            return
        else:
            conn = psycopg2.connect(
                host=database.get("host", DB_HOST),
                port=database.get("port", DB_PORT),
                dbname=database.get("name", DB_NAME),
                user=database.get("username", DB_USER),
                password=database.get("password", DB_PASS),
            )
        conn.autocommit = True
        cur = conn.cursor()
        for table in DROP_TABLES:
            cur.execute(f"DROP TABLE IF EXISTS {table} CASCADE;")
            info(f"已删除表: {table}")
        cur.close()
        conn.close()
        info("数据库表已全部删除")
    except Exception as e:
        error(f"数据库操作失败: {e}")

# ─────────────────────────────────────────────────────────────────
if __name__ == "__main__":
    step_delete_dirs()
    step_drop_tables()
    info("=== 本机清理完成（未删除远端 Git 仓库）===")

FROM ubuntu:24.04

ARG TARGETARCH

RUN apt-get update && \
    apt-get install -y libsqlite3-0 git && \
    rm -rf /var/lib/apt/lists/*

# 创建非root用户
RUN groupadd -r appgroup && useradd -r -g appgroup appuser 
WORKDIR /app

# 根据目标架构复制预构建的二进制文件
COPY --chown=appuser:appgroup ${TARGETARCH}/wp-station /app/wp-station

# 复制静态资源
COPY --chown=appuser:appgroup web/dist /app/web/dist
# 复制运行配置
COPY --chown=appuser:appgroup config /app/config

# 本地仓库由非 root 进程克隆；部署时应将此目录挂载为持久化卷。
RUN mkdir -p /app/git_repos && chown appuser:appgroup /app/git_repos

USER appuser

EXPOSE 8081
CMD ["/app/wp-station"]

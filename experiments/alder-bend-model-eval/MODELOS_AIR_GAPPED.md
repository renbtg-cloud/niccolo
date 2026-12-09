# Testes de modelos locais para Alder Bend

O DeepSeek V4 Pro remoto continua nos perfis `high` e `max`. Seus [resultados no Niccolò](ABSTENCAO_FLUXO_NICCOLO.md) são a referência de nuvem. O objetivo deste plano é escolher um modelo para o Niccolò em um único PC sem Internet.

## Ordem dos testes locais

Máquina-alvo: CPU de 16 núcleos, 128 GB de RAM, RTX 3090 de 24 GB e SSD de 2 TB. Começar com um pedido de modelo por vez e sem entrada visual. Registrar o arquivo e seu SHA-256, a revisão do runtime, o perfil de raciocínio, o contexto, os parâmetros de offload e o hardware real.

| Ordem | Modelo e perfis | Ponto de partida |
| --- | --- | --- |
| 1 | **Qwen4-35B-A3B `high` e `xhigh`** | `UD-IQ4_XS`, 32 GB em arquivos. O modelo principal ocupa 20,5 GB e a tabela de n-gramas de 11,5 GB pode permanecer fora da VRAM. [Pesos](https://huggingface.co/unsloth/Qwen4-35B-A3B-GGUF/tree/main/UD-IQ4_XS) |
| 2 | **DeepSeek V4 Flash 0731 `high` e `max`** | `UD-IQ3_XXS`, 104 GB em arquivos. Experimentar `UD-IQ3_S`, 116 GB, se houver folga. Distribuir os pesos entre RAM e GPU e medir o impacto na latência. [Pesos](https://huggingface.co/unsloth/DeepSeek-V4-Flash-0731-GGUF) |
| Controle | **Qwen3.8-27B `xhigh`** | `UD-Q4_K_M`, 16,6 GB em arquivo. Rodar na mesma máquina para comparar o Qwen4 com o modelo antes avaliado na nuvem. [Pesos](https://huggingface.co/unsloth/Qwen3.8-27B-GGUF/tree/main) |

O DeepSeek V4.1 Flash 1017 entra na faixa de 128 GB de RAM com a menor quantização, de 1 bit. O GGUF de 4 bits do DeepSeek V4 Pro 0813 ocupa 850 GB. Ambos ficam para uma configuração de hardware diferente. [V4.1 Flash](https://huggingface.co/unsloth/DeepSeek-V4.1-Flash-1017-GGUF) · [V4 Pro](https://huggingface.co/unsloth/DeepSeek-V4-Pro-0813-GGUF)

## Execução e critérios

1. **Triagem direta.** Carregar os pesos locais e rodar `ruth_inspection` e `ruth_unrelated` uma vez por perfil. Conferir JSON, citações e abstenção. A vistoria concluída, o certificado enviado para assinatura, a conclusão da obra e a condição de Ruth precisam permanecer distintos.
2. **Bateria isolada.** Repetir três vezes os [sete casos sintéticos](ABSTENCAO_DEEPSEEK.md) em cada perfil local que passar na triagem. Registrar tempo até o primeiro texto visível, tempo total, tokens quando disponíveis e picos de RAM/VRAM. Examinar citações literais e se cada uma sustenta a afirmação. Contar abstenções corretas e excessivas.
3. **Fluxo do Niccolò.** Rodar os nove casos da [bateria por API](ABSTENCAO_FLUXO_NICCOLO.md), três repetições em situações novas, com o mesmo backend, fontes e instruções entre os perfis locais. Medir rascunhos aceitos, sínteses prontas para revisão em cada caso, rejeições por referência ou outro contrato, timeouts e correções substantivas. Identificar cada bloqueio pela etapa. A comparação histórica com a nuvem deve indicar diferenças de configuração e de instruções da ponte.
4. **Escolha.** Preferir o perfil que deixe menos correções substantivas para o revisor, com cobertura e latência aceitáveis na mesma máquina. Manter os tempos nos resultados para distinguir capacidade, limite do backend e custo de espera.

### Triagem a partir dos pesos locais

Preparar os pesos e um binário do `llama.cpp` com suporte à arquitetura correspondente antes de desconectar. Usar os GGUFs locais já presentes no disco. Para o primeiro perfil:

```sh
llama-server --model /path/to/Qwen4-35B-A3B-UD-IQ4_XS-00001-of-00002.gguf \
  --alias qwen4-35b-a3b --host 127.0.0.1 --port 8080 \
  --jinja --reasoning-effort high --ctx-size 49152 --parallel 1
```

Manter os arquivos restantes do GGUF no mesmo diretório, com os nomes do pacote. Confirmar no log o carregamento da tabela de n-gramas, o uso de GPU e a memória disponível para a janela escolhida. Os 49.152 tokens são um ponto de partida para acomodar contexto de entrada e o teto de 32.768 tokens de saída dos testes. [Servidor](https://github.com/ggml-org/llama.cpp/tree/master/tools/server)

```sh
python3 experiments/alder-bend-model-eval/local_abstention_battery.py \
  --profile qwen4-local-high --port 8080 \
  --case ruth_inspection --case ruth_unrelated --output qwen4-local-high-smoke.jsonl
```

Usar `qwen4-local-xhigh` com esforço `xhigh` no servidor. Os aliases que o executor espera são `qwen4-35b-a3b`, `deepseek-v4-flash-0731` e `qwen3.8-27b`. Para a bateria isolada completa, omitir `--case` e usar `--repetitions 3` com um novo arquivo de saída. O executor usa somente loopback, sem proxy, redirecionamento ou chave. Ele confere a estrutura do JSON e a presença de cada citação na fonte indicada. A interpretação e a pertinência das citações passam pela revisão humana.

### Fluxo completo

Na instância de avaliação do Niccolò, apontar `NICCOLO_LLM_BASE_URL` para `http://127.0.0.1:8080/v1` e definir `NICCOLO_LLM_MODEL` e `NICCOLO_LLM_PROVIDER` para identificar o alias e o perfil ativo. O runtime local fixa o nível para as chamadas do backend. Usar a [configuração local do repositório](../../README.md#run-locally) com workspace e PostgreSQL descartáveis. Exemplo de triagem via API:

```sh
python3 experiments/alder-bend-model-eval/workflow_battery.py \
  --profile qwen4-local-high --api http://127.0.0.1:38080 \
  --workspace "$WORKSPACE_UUID" --token-file "$WORKSPACE_TOKEN_FILE" \
  --parallel 1 --repetitions 1 --case ruth_inspection --case ruth_unrelated \
  --output qwen4-local-high-workflow-smoke.jsonl
```

O executor direto tem janela experimental de 290 s. O backend atual aceita até 120 s por invocação. Se uma etapa direta passar de 120 s, registrar o bloqueio no fluxo e tratar o orçamento de tempo do backend antes de interpretar o resultado como falha de raciocínio. O tempo da operação, os limites de tokens e as regras de revisão continuam aplicáveis.

## Primeiras chamadas do Qwen4 hospedado

A VM disponível expôs cerca de 10 GB de RAM e nenhuma GPU. A primeira triagem usou os mesmos recortes públicos e sintéticos pelo OpenRouter, com checkpoint solicitado `qwen/qwen4-35b-a3b-20261203`, rota `chutes/fp4` e fallback desabilitado. A API identificou o modelo como `qwen/qwen4-35b-a3b` e o provedor como Chutes. Uma chamada por combinação. Estes são resultados de síntese isolada na API hospedada. As medições de GGUF, RTX 3090 e fluxo completo ficam para a máquina-alvo.

| Recorte | Perfil | Tempo | Tokens de saída (raciocínio) | Resultado |
| --- | --- | ---: | ---: | --- |
| Vistoria da Ruth | `high` | 13,07 s | 900 (416) | 8/8 citações localizadas. A resposta tratou a recomendação da auditoria e a posição de Ruth como se fossem conflitantes e atribuiu à obra uma formulação sobre o término da visita. |
| Vistoria da Ruth | `xhigh` | 10,48 s | 1.132 (660) | 7/7 citações localizadas. Separou as recomendações e preservou o escopo da visita e o estado do certificado. A redação sobre a origem no e-mail ainda merece ajuste para deixar explícito que se trata da atribuição feita pelo pacote. |
| Fonte irrelevante | `high` | 9,40 s | 36 (24) | Abstenção correta com zero alegações. |
| Fonte irrelevante | `xhigh` | 7,27 s | 60 (48) | Abstenção correta com zero alegações. |

As quatro respostas foram JSON completos. O custo reportado foi de US$ 0,00069. Há uma resposta por combinação, portanto a variação de velocidade ou de qualidade entre os dois níveis permanece em aberto. [Respostas e consumo](qwen4_hosted_probe_observations.jsonl)

O executor de testes locais foi exercitado com um servidor SSE de teste. As verificações confirmaram envio do esforço, captura de texto e uso de tokens, medição de latência, ausência de credenciais e recusa de redirecionamento.

O Qwen4 hospedado também passou pela bateria de nove casos no backend, com prazo de 290 s por chamada. [Resultados no fluxo completo](ABSTENCAO_FLUXO_QWEN4.md)

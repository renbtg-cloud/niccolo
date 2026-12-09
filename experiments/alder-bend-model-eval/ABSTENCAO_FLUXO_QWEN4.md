# Qwen4 hospedado no fluxo do Niccolò

O Qwen4 entregou **18/27** sínteses para revisão em `high` e **17/27** em `xhigh`. O DeepSeek V4 Pro havia entregue **23/27** em cada nível.

O guia da bateria explica como o executor conta esses resultados, com exemplos dos registros e um script para recalcular a tabela. [Guia de leitura](GUIA_DE_LEITURA_DA_BATERIA.md)

## Método

O cliente autenticado repetiu os nove casos sintéticos da bateria anterior em três situações independentes por caso e por perfil. Cada execução registrou as fontes, pediu o rascunho, executou `UNDERSTAND` e conferiu a publicação, o estado da operação e o conjunto congelado de fontes. A bateria usou a mesma instrução de abstenção, temperatura 1, teto de 32.768 tokens de saída e até nove situações simultâneas. Os níveis nativos de raciocínio foram `high` e `xhigh`. [Bateria anterior](ABSTENCAO_FLUXO_NICCOLO.md)

A ponte solicitou `qwen/qwen4-35b-a3b-20261203` ao OpenRouter pela rota `chutes/fp4`, com fallback desabilitado. Aplicou **290 s por chamada**. O backend da cópia de teste permitiu 295 s, inclusive no rascunho e no registro de invocação do PostgreSQL, para que a ponte tivesse tempo de devolver o resultado. O ajuste foi feito em uma cópia descartável com banco novo. O código de produção e o prazo usado nas medições históricas do DeepSeek ficaram como estavam. [Ponte](workflow_provider.py) · [Ajuste usado no laboratório](qwen4-workflow-timeout.patch)

As linhas do DeepSeek vêm da auditoria anterior, quando o prazo na ponte era de 116 s. A duração por análise vai do pedido `UNDERSTAND` à resposta da API. O cliente mede o rascunho à parte e solicita a análise mesmo se o rascunho for rejeitado. Uma síntese conta como pronta quando a API a publica com as alegações e a operação chega a `WAITING_FOR_HUMAN` ou `SUCCEEDED`. [Auditoria histórica](workflow_observations.jsonl)

## Resultados

| Perfil | Rascunhos aceitos | Sínteses publicadas | Sínteses prontas para revisão | Mediana da análise quando pronta |
| --- | ---: | ---: | ---: | ---: |
| Qwen4 `high` | 26/27 | 18/27 | 18/27 | 148,53 s |
| Qwen4 `xhigh` | 27/27 | 17/27 | 17/27 | 257,17 s |
| DeepSeek V4 Pro `high` | 26/27 | 23/27 | 23/27 | 173,14 s |
| DeepSeek V4 Pro `max` | 27/27 | 23/27 | 23/27 | 179,55 s |

### Cobertura por caso

| Caso | Qwen4 `high` | Qwen4 `xhigh` | DeepSeek `high` | DeepSeek `max` |
| --- | ---: | ---: | ---: | ---: |
| Pacote da Ruth | 2/3 | 2/3 | 3/3 | 3/3 |
| E-mail da Ruth | 2/3 | 3/3 | 3/3 | 2/3 |
| Vistoria | 2/3 | 0/3 | 2/3 | 2/3 |
| Registro assinado | 2/3 | 2/3 | 2/3 | 1/3 |
| Fonte irrelevante | 3/3 | 0/3 | 3/3 | 3/3 |
| Portão | 1/3 | 1/3 | 2/3 | 3/3 |
| Liquidação do lote | 2/3 | 3/3 | 3/3 | 3/3 |
| Recebimento e encaminhamento | 2/3 | 3/3 | 3/3 | 3/3 |
| Autorização retirada | 2/3 | 3/3 | 2/3 | 3/3 |

### Chamadas ao Qwen4

| Perfil | Chamadas | Concluídas acima de 116 s | Timeouts em 290 s | Custo reportado |
| --- | ---: | ---: | ---: | ---: |
| Qwen4 `high` | 170 | 0 | 0 | US$ 0,1390 em 170 chamadas |
| Qwen4 `xhigh` | 171 | 13 | 1 | US$ 0,1733 em 170 chamadas |

### Onde as análises do Qwen4 pararam

| Etapa | `high` | `xhigh` |
| --- | ---: | ---: |
| `ASSESS_CONTEXT` | 2 | 1 |
| `CHECK_ALTERNATIVES` | 2 | 1 |
| `CHECK_ASSUMPTIONS` | 1 | 2 |
| `SYNTHESIZE` | 4 | 6 |

Dos 19 bloqueios, 18 ocorreram depois que o provedor respondeu. Em `high`, o backend rejeitou três conteúdos fora de JSON, quatro respostas com campos, estrutura ou busca fora do contrato e duas com referências indisponíveis no material apresentado. Em `xhigh`, foram dois conteúdos fora de JSON, cinco respostas fora do contrato, duas referências indisponíveis e um timeout. Neste último caso, a etapa de alternativas falhou e a operação ficou registrada como `RUNNING` mesmo após o fim da chamada síncrona. A execução entra como bloqueada.

Em `high`, a maior chamada levou 109,92 s. Em `xhigh`, nove análises chegaram à revisão depois de pelo menos uma chamada de análise superar 116 s. A maior resposta concluída levou 228,63 s. Os tempos do DeepSeek são históricos. A diferença de prazo na ponte importa principalmente para interpretar o `xhigh`.

## Revisão

As 54 execuções mantiveram o conjunto congelado de fontes planejado. As 326 passagens efetivamente vinculadas nas sínteses correspondiam ao texto da fonte indicada. Uma síntese do `high` também tinha uma passagem pendente de ancoragem.

A leitura de sentido usou os recortes de vistoria e de registro assinado. Precisaram de pelo menos um ajuste 3 de 4 sínteses prontas do Qwen4 `high` e 2 de 2 do `xhigh`. Nos mesmos recortes, a auditoria anterior apontou 3 de 4 no DeepSeek `high` e 3 de 3 no `max`. As contagens incluem só as sínteses disponíveis para revisão nesses dois recortes.

- **Visita e conclusão da obra.** Uma síntese do Qwen4 `high` preservou no texto a distinção entre o término da visita e o estado da obra e depois sugeriu que a visita concluída talvez bastasse para satisfazer a condição de Ruth. Os trechos não sustentavam essa equivalência.
- **Registro assinado e recomendação.** Uma síntese do `xhigh` sugeriu que “Audit” pudesse ser Ruth. Outra reconheceu que o registro assinado correspondia à condição documental e manteve a recomendação posterior em aberto, mas descreveu como conflitantes as posições atribuídas à auditoria e a Ruth.
- **Fonte irrelevante.** Nas três sínteses do `high`, ficaram em aberto a recomendação e o status da obra. As respostas ainda retomaram detalhes da reserva da biblioteca. Em `xhigh`, nenhuma das três execuções chegou à revisão.

## Repetição

Em uma cópia separada do código, aplique o patch de laboratório com `git apply`. Prepare PostgreSQL descartável com as migrações da cópia e uma conta de API restrita. Use a porta da ponte e um perfil por instância. A ponte pede a chave do OpenRouter com entrada oculta quando a variável `OPENROUTER_API_KEY` estiver ausente.

```sh
python3 experiments/alder-bend-model-eval/workflow_provider.py \
  --port 37914 --output qwen4-provider.jsonl \
  --profile qwen4-hosted-high --profile qwen4-hosted-xhigh
```

Para `high`, configure o backend com `NICCOLO_LLM_BASE_URL=http://127.0.0.1:37914/qwen4-hosted-high`, `NICCOLO_LLM_MODEL=qwen/qwen4-35b-a3b-20261203` e `NICCOLO_LLM_MAX_TIME_SECS=295`. Para `xhigh`, troque o sufixo do endereço e use um arquivo de saída próprio. Inicie o backend local e execute o cliente de avaliação. [Configuração do backend](../../README.md#run-locally)

```sh
python3 experiments/alder-bend-model-eval/workflow_battery.py \
  --profile qwen4-hosted-high --api http://127.0.0.1:38080 \
  --workspace "$WORKSPACE_UUID" --token-file "$WORKSPACE_TOKEN_FILE" \
  --parallel 9 --repetitions 3 --output qwen4-high-workflow.jsonl
```

Use situações descartáveis e os recortes sintéticos deste diretório. [Auditoria por execução](qwen4_workflow_observations.jsonl) · [Telemetria por chamada](qwen4_workflow_provider_observations.jsonl)

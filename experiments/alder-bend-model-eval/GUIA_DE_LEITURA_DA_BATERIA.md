# Como ler os testes de modelos do Niccolò

Na comparação do Qwen4 com o DeepSeek, **18/27** significa que, em 27 execuções do Qwen4 `high`, **18 deixaram uma síntese disponível para revisão no Niccolò**. O código também mede se o rascunho foi aceito, onde a análise parou e quanto tempo levou. A leitura do conteúdo estima que correções um revisor ainda precisaria fazer. [Resultados do Qwen4](ABSTENCAO_FLUXO_QWEN4.md)

## O que estamos contando

| Unidade | O que significa | Exemplo nesta rodada |
| --- | --- | --- |
| **Caso** | Uma pergunta de investigação com um conjunto definido de trechos e critérios de avaliação. | Na vistoria da Ruth, o registro diz que a **visita** terminou e que o certificado **foi enviado para assinatura**. A pergunta inclui o estado da obra. |
| **Execução** | Um caso rodado uma vez, com uma situação nova no Niccolò e um perfil de modelo. | Nove casos, três repetições por caso, dão **27 execuções por perfil**. Os dois perfis do Qwen4 somam **54 execuções**. |
| **Chamada ao modelo** | Uma requisição que a ponte faz ao provedor em nome do Niccolò. | Uma execução pode chamar o modelo para rascunhar, avaliar o contexto, checar alternativas, sintetizar e questionar a síntese. Foram **341 chamadas** ao Qwen4, incluindo os rascunhos. |

Um **perfil** combina modelo, rota de acesso e nível de raciocínio. Na rodada do Qwen4, `high` e `xhigh` usam o mesmo modelo e rota, com níveis de raciocínio diferentes. As três repetições mostram variação sob a mesma configuração. A bateria continua tendo nove casos distintos. O cliente registra as fontes sintéticas e envia a pergunta investigativa. O catálogo mantém os critérios junto aos casos para orientar a revisão. [Catálogo da bateria](workflow_battery.py) · [Dois casos adicionais](workflow_holdouts.json)

## O que acontece numa execução

| O que o teste faz | Como verifica | Onde aparece |
| --- | --- | --- |
| **Cria a situação e registra as fontes.** | Usa a API autenticada. Cada trecho vira uma representação parcial, com rótulo, atribuição e escopo. | IDs da situação e da análise, histórico das representações. |
| **Pede um rascunho de entrada.** | Envia ao Workbench os trechos com seus rótulos e atribuições. O backend verifica objetos, tipos, relações e índices. Cada objeto precisa citar literalmente um trecho contíguo do texto enviado. O cliente registra também a correspondência entre esses trechos e as fontes do caso. | `draft_ok`, `draft_http`, `draft_elapsed_ms`. |
| **Dispara a análise.** | Envia `UNDERSTAND` por chamada síncrona. A análise usa as representações já registradas na situação. O cliente pede a análise mesmo se o rascunho for rejeitado. | `operation_id`, `elapsed_ms`, `state`, `operation_error`. |
| **Confere a publicação.** | Lê o resultado em `/output` e a visão de alegações em `/bff/epistemic`. O indicador `published` exige que as duas consultas tenham sucesso. | `published`, `answer`, `coverage`, `claims`. |
| **Confere a chegada à revisão.** | Exige `published` **e** que a chamada síncrona termine com `WAITING_FOR_HUMAN` ou `SUCCEEDED`. A visão de alegações pode estar vazia. | `ready`. O executor imprime `review` quando a condição vale e `held` nos demais casos. |
| **Confere o conjunto congelado de fontes.** | Consulta o histórico de cada representação e procura o ID da análise. Compara os IDs esperados com os encontrados, confere a contagem do pacote, exige que o pacote de representações esteja sem truncamento e que as rotas de suporte do Workbench estejam vazias. | `isolated`. As 54 execuções passaram, inclusive as que pararam antes de publicar. |

O executor consulta a publicação mesmo se a chamada síncrona falhar. Assim, se uma síntese já estiver acessível e uma etapa posterior falhar, ela pode aparecer com `published = true` e `ready = false`. Nesta rodada, as contagens de publicação e prontidão coincidiram. [Cliente e condições de aceite](run.py) · [Validador de rascunho](../../src/epistemic_input_draft.rs)

## Como se descobre por que uma análise parou

Uma chamada que termina no provedor ainda precisa passar pelo backend. Para localizar o bloqueio, leio a etapa em `failed_steps`, o registro de invocação e a telemetria da ponte ligada ao mesmo `operation_id`.

| Checagem | Como foi feita | Resultado no Qwen4 |
| --- | --- | ---: |
| **Prazo da chamada** | Na ponte, o tempo corre desde o início da requisição. Antes de cada leitura do streaming, ela limita a espera ao tempo restante. O backend descartável tinha 295 s para permitir que a ponte encerrasse a chamada em 290 s e devolvesse o resultado. | 1 timeout |
| **JSON** | Depois que a ponte devolve o texto recebido, o adaptador Rust lê o conteúdo da mensagem e tenta decodificá-lo como JSON. | 5 análises barradas |
| **Contrato da etapa** | O backend interpreta o JSON segundo o tipo esperado da etapa. Valida campos, estrutura, autoria e regras específicas. Uma busca, por exemplo, é admitida na etapa de alternativas. | 9 análises barradas por estrutura, campos ou busca |
| **Referências ao material apresentado** | O backend confere se as fontes citadas e os alvos de lacunas resolvem para fontes apresentadas na análise. | 4 análises barradas |

Os bloqueios da tabela são os da **análise**, sem somar as rejeições de rascunho. Foram **9 em `high`** e **10 em `xhigh`**. Para detalhar as rejeições, o diagnóstico cruzou o registro de falha com uma reaplicação dos validadores Rust sobre o pedido e a resposta guardados. A etapa pode falhar mesmo com `invocation_status = SUCCEEDED`, que indica que a invocação retornou uma resposta que o adaptador pôde registrar. [Ponte e telemetria](workflow_provider.py) · [Adaptador JSON](../../src/model_adapter.rs) · [Validação por etapa](../../src/agentic_runtime.rs)

### Três exemplos que ajudam a ler os registros

| Execução | O que aconteceu | Como entra na contagem |
| --- | --- | --- |
| **Registro assinado, Qwen4 `high`, repetição 1** | Rascunho aceito. Em `ASSESS_CONTEXT`, o provedor respondeu e o backend rejeitou uma lacuna cujo alvo estava ausente do conjunto congelado. | Soma um rascunho aceito e uma análise barrada. |
| **Registro assinado, Qwen4 `high`, repetição 2** | O rascunho recebeu HTTP 502 com `model returned an invalid draft`. A análise seguiu com as fontes já registradas, publicou e chegou a `WAITING_FOR_HUMAN`. | Soma uma síntese pronta, com `draft_ok = false`. |
| **Fonte irrelevante, Qwen4 `xhigh`, repetição 1** | A chamada de `CHECK_ALTERNATIVES` atingiu 290 s. O backend marcou a etapa como falha e a operação ainda aparecia como `RUNNING` no banco após o erro síncrono. | Soma um timeout de chamada e uma análise barrada. |

Os três registros podem ser encontrados pelos campos `profile`, `case` e `repetition`. Os identificadores dos casos são `ruth_signed` e `ruth_unrelated`. [Auditoria por execução](qwen4_workflow_observations.jsonl)

## Como avaliar o conteúdo que chegou à revisão

**Âncora textual.** O backend tenta localizar o trecho na representação indicada. Uma representação fora do conjunto apresentado pode barrar a síntese. Uma passagem que ficou sem localização pode aparecer como pendência em uma síntese publicada. Na rodada, a conferência da auditoria encontrou **326 de 326 passagens efetivamente vinculadas** no texto da fonte indicada e **uma passagem pendente**. A contagem de 326 usa só vínculos efetivados. [Validação e resolução de passagens](../../src/model_artifacts.rs)

**Sentido da afirmação.** A revisão lê a resposta, a nota de cobertura e as alegações à luz dos critérios do caso. Procura erros de atribuição, conclusões além do trecho e omissões relevantes. Verifica também se o texto deixa a pergunta em aberto quando a evidência é insuficiente. Uma mudança que corrige vários problemas conta como um ajuste substantivo. Na rodada do Qwen4, a contagem de ajustes comparada ao DeepSeek cobriu os recortes de **vistoria** e **registro assinado**, entre as sínteses que chegaram à revisão. Foram **3/4** no Qwen4 `high`, **2/2** no `xhigh`, **3/4** no DeepSeek `high` e **3/3** no `max` com pelo menos um ajuste. Esses denominadores são pequenos e variam com as sínteses disponíveis. [Resultados da revisão](ABSTENCAO_FLUXO_QWEN4.md#revisão)

**Exemplo.** Na terceira repetição da vistoria em `high`, o backend entregou a síntese e a auditoria confirmou as 11 passagens vinculadas. A saída tinha também uma passagem pendente. Na leitura de sentido, marcamos um ajuste. A síntese sugeria que uma vistoria concluída talvez bastasse para satisfazer a exigência de Ruth de um registro de conclusão da obra. O trecho informa o status da visita. O revisor precisa retirar essa equivalência. [Registro da vistoria, terceira repetição](qwen4_workflow_observations.jsonl)

Na auditoria do Qwen4, `review.edits = []` indica que a saída foi examinada sem ajustes substantivos registrados. Um `review = null` indica ausência dessa avaliação no registro, seja porque a execução parou, seja porque o recorte ficou fora da revisão de conteúdo. As checagens automáticas rodam durante a bateria. As notas de sentido são acrescentadas na leitura dos resultados. [Regras de revisão](README.md#review)

## Como ler tempo, timeout e custo

| Número | Como é calculado | Como interpretar |
| --- | --- | --- |
| **149 s em `high` e 257 s em `xhigh`** | Mediana de `elapsed_ms`, dividida por mil, **só entre as análises prontas** de cada perfil. Cada tempo vai do pedido síncrono `UNDERSTAND` até a resposta da API. | São 18 e 17 análises na mediana, respectivamente. A espera pelo rascunho e as consultas posteriores de verificação são medidas à parte. |
| **13 chamadas do `xhigh` acima de 116 s** | Filtra chamadas concluídas e compara seu campo `seconds` ao corte histórico de 116 s. | O total inclui três rascunhos. Cruzando as outras chamadas por `operation_id`, nove análises **prontas** tiveram ao menos uma etapa acima do corte antigo. |
| **1 timeout em 290 s** | Conta na telemetria o erro `total streaming deadline exceeded`. O tempo é de **uma chamada** ao provedor. | Uma análise inteira pode levar mais de 290 s, pois encadeia chamadas com orçamentos próprios. |
| **US$ 0,1390 e US$ 0,1733** | Soma o campo `usage.cost` reportado pelo OpenRouter. São 170 registros com custo em cada perfil. | No `xhigh`, a chamada que atingiu o timeout ficou sem valor reportado. |

A ponte também registra `first_reasoning_seconds` e `first_visible_seconds` quando recebe o primeiro fragmento de cada tipo. Usa `finish_reason` para identificar o encerramento do streaming. Um `stop` indica que o provedor encerrou a geração. O conteúdo ainda passa pelos validadores do Niccolò. [Telemetria por chamada](qwen4_workflow_provider_observations.jsonl) · [Instrumentação do streaming](abstention_battery.py)

## Recalcular a tabela sem chamar modelos

Na raiz do repositório, rode o trecho abaixo. Ele lê as duas auditorias versionadas e usa apenas a biblioteca padrão do Python.

```sh
python3 - <<'PY'
import json
from pathlib import Path
from statistics import median

root = Path("experiments/alder-bend-model-eval")

def rows(filename):
    with (root / filename).open(encoding="utf-8") as stream:
        return [json.loads(line) for line in stream]

qwen4 = rows("qwen4_workflow_observations.jsonl")
historical = rows("workflow_observations.jsonl")
profiles = {
    "qwen4-hosted-high": qwen4,
    "qwen4-hosted-xhigh": qwen4,
    "deepseek-high": historical,
    "deepseek-max": historical,
}

for profile, audit in profiles.items():
    selected = [row for row in audit if row["profile"] == profile]
    ready = [row for row in selected if row["ready"]]
    total = len(selected)
    accepted = sum(row["draft_ok"] for row in selected)
    published = sum(row["published"] for row in selected)
    seconds = median(row["elapsed_ms"] for row in ready) / 1_000
    print(profile, f"rascunhos {accepted}/{total}",
          f"publicadas {published}/{total}", f"prontas {len(ready)}/{total}",
          f"mediana {seconds:.2f} s")
PY
```

A referência histórica entrega **23/27** sínteses prontas em cada perfil do DeepSeek, ante **18/27** e **17/27** no Qwen4. As duas baterias usam os mesmos nove casos e a mesma condição de prontidão. A rodada do DeepSeek usava 116 s na ponte e serve de referência histórica. Para interpretar a diferença, veja primeiro a cobertura por caso, depois o tempo das análises prontas e, por fim, a causa das análises barradas. [Comparação completa](ABSTENCAO_FLUXO_QWEN4.md#resultados)

## Qual relatório usar

| Pergunta | Onde olhar |
| --- | --- |
| Quantas análises o usuário receberia para revisar no Niccolò? | [Bateria do fluxo completo com o Qwen4 e os resultados históricos do DeepSeek](ABSTENCAO_FLUXO_QWEN4.md) |
| O modelo consegue se abster ou citar bem em uma única resposta, antes de passar pelo Niccolò? | [Bateria de síntese isolada](ABSTENCAO_DEEPSEEK.md) |
| O prazo maior recuperou respostas isoladas que antes estouraram o tempo? | [Repetição das chamadas do Qwen3.8](REPLAY_TIMEOUT_QWEN.md) |

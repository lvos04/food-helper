create table households (
  id uuid primary key,
  name text not null,
  settings jsonb not null default '{}',
  settings_version bigint not null default 1,
  created_at timestamptz not null default now()
);
create table users (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  username text not null,
  pass_hash text not null,
  role text not null check (role in ('beheerder','lid')),
  notify boolean not null default false,
  eater_id uuid,
  external_sub text unique,
  created_at timestamptz not null default now()
);
create unique index users_name on users (lower(username));
create table sessions (
  token_hash text primary key,
  user_id uuid not null references users on delete cascade,
  scope text not null default 'volledig' check (scope in ('volledig','keuken')),
  label text not null default '',
  expires_at timestamptz not null
);
create table codes (
  code_hash text primary key,
  kind text not null check (kind in ('installatie','koppel','uitnodiging')),
  household_id uuid references households on delete cascade,
  user_id uuid references users on delete cascade,
  expires_at timestamptz not null,
  used_at timestamptz
);
-- Kleine documenten met versie: eter, winkel, favoriet, actie, recept, artikel, extra, dag, suggestie, bron
create table docs (
  household_id uuid not null references households on delete cascade,
  kind text not null,
  id uuid not null,
  data jsonb not null,
  version bigint not null default 1,
  updated_at timestamptz not null default now(),
  primary key (household_id, kind, id)
);
create table products (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  chain text not null,
  external_id text,
  data jsonb not null,
  price_cents bigint check (price_cents >= 0),
  price_at timestamptz,
  price_source text not null default '',
  estimated boolean not null default false,
  unique (household_id, chain, external_id)
);
create table prices (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  product_id uuid not null references products on delete cascade,
  cents bigint not null check (cents >= 0),
  observed_at timestamptz not null,
  source text not null,
  regular boolean not null default true,
  unique (product_id, observed_at, source)
);
create table catalog_items (
  chain text not null,
  ext_id text not null,
  name text not null,
  size text not null,
  cents bigint not null,
  observed_at timestamptz,
  primary key (chain, ext_id)
);
create table ratings (
  household_id uuid not null references households on delete cascade,
  eater_id uuid not null,
  recipe_id text not null,
  rating text not null,
  primary key (household_id, eater_id, recipe_id)
);
create table plans (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  shop_date date not null,
  revision int not null,
  status text not null check (status in ('voorstel','actief','vervangen')),
  store_id uuid,
  advice jsonb not null,
  input_hash text not null,
  reason text not null,
  demo boolean not null default false,
  created_at timestamptz not null default now(),
  unique (household_id, shop_date, revision)
);
create unique index one_active_plan on plans (household_id, shop_date) where status = 'actief';
create table trips (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  plan_id uuid not null references plans,
  shop_date date not null,
  store jsonb not null,
  offers jsonb not null,
  status text not null check (status in ('onderweg','afgerond')),
  started_at timestamptz not null default now()
);
create unique index one_open_trip on trips (household_id) where status = 'onderweg';
create table trip_items (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  trip_id uuid not null references trips on delete cascade,
  line jsonb not null,
  count bigint not null check (count >= 0),
  state text not null default 'open' check (state in ('open','gepakt','uitverkocht')),
  done_by uuid,
  version bigint not null default 1
);
create table events (
  event_id uuid not null,
  household_id uuid not null references households on delete cascade,
  device_id text not null,
  user_id uuid,
  operation text not null,
  entity_id text,
  payload jsonb not null,
  status int not null,
  receipt jsonb not null,
  at timestamptz not null default now(),
  primary key (household_id, event_id)
);
create table purchases (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  trip_id uuid unique references trips,
  shop_date date not null,
  chain text not null,
  expected_cents bigint not null,
  paid_cents bigint,
  stock_pot_cents bigint not null default 0,
  receipt_hash text,
  data jsonb not null default '{}',
  at timestamptz not null default now(),
  unique (household_id, receipt_hash)
);
create table lots (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  data jsonb not null,
  qty bigint not null check (qty >= 0),
  version bigint not null default 1
);
create table movements (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  lot_id uuid not null references lots on delete cascade,
  product_group text not null,
  delta bigint not null,
  reason text not null,
  ref text not null,
  at timestamptz not null default now(),
  unique (lot_id, reason, ref)
);
create table cooked (
  household_id uuid not null references households on delete cascade,
  recipe_id text not null,
  date date not null,
  primary key (household_id, date, recipe_id)
);
create table jobs (
  id uuid primary key,
  household_id uuid references households on delete cascade,
  kind text not null,
  dedupe text not null,
  status text not null check (status in ('bezig','klaar','mislukt')),
  result jsonb,
  error text,
  at timestamptz not null default now()
);
create unique index jobs_once on jobs (coalesce(household_id, '00000000-0000-0000-0000-000000000000'::uuid), kind, dedupe);
create table notifications (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  user_id uuid not null references users on delete cascade,
  dedupe text not null,
  title text not null,
  body text not null,
  due_at timestamptz not null,
  delivered_at timestamptz,
  unique (user_id, dedupe)
);
create table busy_times (
  household_id uuid not null references households on delete cascade,
  starts_at timestamptz not null,
  ends_at timestamptz not null,
  primary key (household_id, starts_at, ends_at)
);
create table ai_usage (
  id uuid primary key,
  household_id uuid not null references households on delete cascade,
  function text not null,
  provider text not null,
  state text not null check (state in ('gereserveerd','afgerekend','onzeker','vrijgegeven')),
  reserved_microcents bigint not null,
  actual_microcents bigint,
  useful boolean,
  local_useful boolean,
  millis bigint,
  at timestamptz not null default now()
);
create table changes (
  seq bigserial primary key,
  household_id uuid not null references households on delete cascade,
  kind text not null,
  entity_id text not null,
  at timestamptz not null default now()
);
create index changes_cursor on changes (household_id, seq);
create table links (
  household_id uuid references households on delete cascade,
  name text not null,
  data jsonb not null,
  primary key (name)
);

"""Vult een LEGE proefinstallatie met verzonnen prijzen. Nooit gebruiken op een echte installatie.

Gebruik: python3 scripts/proefgegevens.py http://127.0.0.1:8080 INSTALLATIECODE
"""
import json,sys,urllib.request,uuid,datetime,re
B=sys.argv[1]; code=sys.argv[2]
tok=None
def c(m,p,b=None,raw=False):
    r=urllib.request.Request(B+"/api/v1"+p,method=m,data=None if b is None else (b.encode() if raw else json.dumps(b).encode()))
    if not raw: r.add_header("content-type","application/json")
    if tok: r.add_header("authorization","Bearer "+tok)
    return json.load(urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r))
tok=c("POST","/setup",{"code":code,"username":"Leon","password":"proefwachtwoord","client":"android"})["token"]
s=c("GET","/settings"); s["data"]["integrations"]["checkjebon"]=False; s["data"]["month_budget_cents"]=30000; s["data"]["budget_cents"]=7000
c("PUT","/settings",{"data":s["data"]})
for ch,n in (("ah","Albert Heijn"),("jumbo","Jumbo")): c("PUT","/docs/winkel/"+str(uuid.uuid4()),{"data":{"chain":ch,"name":n,"active":True}})
g=c("GET","/stock")["groups"]; rows=["store_id,channel,sku,name,amount,unit,cents,valid_from,valid_until,source,observed_at,group,allergens"]
al={i["slug"]:i["allergens"] for r in c("GET","/recipes")["recipes"] for i in r["ingredients"]}
d=datetime.date.today().isoformat()
for k,i in enumerate(g):
  for j,ch in enumerate(("ah","jumbo")):
    a,u={"g":(500,"g"),"ml":(1000,"ml")}.get(i["unit"],(6,"stuk"))
    rows.append(f'{ch},winkel,{ch}-{k},{i["name"]},{a},{u},{100+k*37%200+j*15},,,proefprijs,{d},{i["slug"]},{"+".join(al.get(i["slug"],[])) or "geen"}')
c("POST","/import/prices","\n".join(rows),True)
e=c("GET","/docs/eter"); c("POST","/rules/confirm",{"eaters":[{k:x["data"][k] for k in("id","allergies","diets")} for x in e]})
w=c("GET","/week"); p=c("GET","/products?group=penne&chain=ah")["products"][0]
i=str(uuid.uuid4()); c("PUT","/docs/actie/"+i,{"data":{"id":i,"chain":"ah","product_ids":[p["id"]],"kind":{"type":"buy_n_pay_m","n":2,"m":1},"valid_from":w["plan"]["shop_date"],"valid_to":w["plan"]["shop_date"]}})
f=str(uuid.uuid4()); c("PUT","/docs/favoriet/"+f,{"data":{"id":f,"group":"chips","name":"Chips","mode":"always","packs":2}})
print("ok")
